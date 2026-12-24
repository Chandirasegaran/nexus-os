//! The panel at the side: what comes next, or how it sounds.

use super::library::virtual_rows;
use super::{BODY, HEAD, ROW_H, SMALL, empty, line, tool};
use crate::app::{Msg, MusicApp, SidePanel};
use iced::widget::{Space, column, container, mouse_area, row, sensor, space, text};
use iced::{Alignment, Element, Length};
use nexus_app::Kind;
use nexus_music::model;
use nexus_music::player::{BANDS, PRESETS};
use nexus_ui::{Ui, glyph};
use std::path::Path;

fn head<'a>(ui: Ui, title: &'a str, panel: SidePanel, extra: Option<Element<'a, Msg>>) -> Element<'a, Msg> {
    let mut all = row![text(title).size(HEAD).font(nexus_ui::bold()).color(ui.ink()), space::horizontal()]
        .spacing(8)
        .align_y(Alignment::Center);
    if let Some(e) = extra {
        all = all.push(e);
    }
    all = all.push(tool(ui, glyph::CLOSE, "Close (Esc)", false, Some(Msg::ToggleSide(panel))));
    container(all).padding([8, 16]).into()
}

fn queued<'a>(app: &MusicApp, ui: Ui, at: usize, width: f32) -> Element<'a, Msg> {
    let Some(item) = app.now.queue.items.get(at) else {
        return Space::new().height(ROW_H).into();
    };
    let track = app.lib.get(&item.path);
    let stem = || Path::new(&item.path).file_stem().map(|s| s.to_string_lossy().into_owned());
    let title = track.map_or_else(|| stem().unwrap_or_default(), |t| t.title.clone());
    let artist = track.map_or("", |t| t.artist_name());
    let current = at == app.now.queue.at;
    let held = app.drag.is_some_and(|d| d.at == at && d.moved);
    let font = if current { nexus_ui::bold() } else { nexus_ui::ui_font() };
    let words = column![
        line(&title, width - 100.0, BODY, ui.ink()).font(font),
        line(artist, width - 100.0, SMALL, ui.mute()),
    ];
    let sign: Element<'a, Msg> = if current {
        ui.symbol(glyph::PLAY, 16.0)
    } else {
        Space::new().into()
    };
    let cells = row![container(sign).width(16), container(words).width(Length::Fill).clip(true)]
        .spacing(8)
        .align_y(Alignment::Center);
    let cells = container(cells)
        .padding([0, 8])
        .center_y(ROW_H)
        .style(move |_| container::Style {
            background: held.then(|| ui.hover().into()),
            border: iced::border::rounded(8),
            ..container::Style::default()
        });
    let grab = mouse_area(cells)
        .on_press(Msg::DragStart(at))
        .on_enter(Msg::DragOver(at))
        .on_release(Msg::DragEnd)
        .interaction(iced::mouse::Interaction::Grab);
    let remove = tool(ui, glyph::CLOSE, "Remove", false, Some(Msg::QueueRemove(at)));
    container(row![grab, remove].align_y(Alignment::Center))
        .padding([0, 8])
        .height(ROW_H)
        .into()
}

fn queue<'a>(app: &'a MusicApp, ui: Ui, width: f32) -> Element<'a, Msg> {
    let n = app.now.queue.items.len();
    let clear = (n > 0).then(|| ui.button("Clear", Kind::Plain, Some(Msg::QueueClear), false).into());
    let body: Element<'a, Msg> = if n == 0 {
        empty(ui, "Nothing is queued. Add songs from their menu.".into(), None)
    } else {
        let rows = virtual_rows(app.queue_y, app.queue_h, n, |i| queued(app, ui, i, width));
        let list = ui
            .scroll(rows)
            .height(Length::Fill)
            .on_scroll(|v| Msg::QueueScrolled(v.absolute_offset().y, v.bounds().height));
        sensor(list)
            .on_show(move |s| Msg::QueueScrolled(0.0, s.height))
            .into()
    };
    column![head(ui, "Up next", SidePanel::Queue, clear), body].into()
}

fn choices<'a>(ui: Ui, names: &[(String, bool, Msg)]) -> Element<'a, Msg> {
    let mut all = column![].spacing(4);
    for three in names.chunks(3) {
        let mut line = row![].spacing(4);
        for (name, on, message) in three {
            let kind = if *on { Kind::Raised } else { Kind::Plain };
            let button = ui.button(name.clone(), kind, Some(message.clone()), false);
            line = line.push(button.width(Length::FillPortion(1)));
        }
        all = all.push(line);
    }
    all.into()
}

fn bands<'a>(app: &MusicApp, ui: Ui) -> Element<'a, Msg> {
    let mut all = column![];
    for (i, name) in BANDS.iter().enumerate() {
        let gain = app.now.eq[i];
        let value = (gain.round() as i32 + 12).clamp(0, 24) as u32;
        let slider = ui.slider(0..=24, value, move |v| Msg::Band(i, v as f32 - 12.0));
        let shown = ui.muted(format!("{:+} dB", gain.round() as i32)).size(SMALL);
        all = all.push(
            row![
                ui.muted(format!("{name} Hz")).size(SMALL).width(56),
                slider,
                container(shown).width(48).align_x(Alignment::End),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        );
    }
    all.into()
}

fn sound<'a>(app: &'a MusicApp, ui: Ui) -> Element<'a, Msg> {
    let chosen = model::preset_index(&app.now.eq);
    let presets: Vec<_> = PRESETS
        .iter()
        .enumerate()
        .map(|(i, (name, _))| ((*name).to_owned(), chosen == Some(i), Msg::Preset(i)))
        .collect();
    let speeds: Vec<_> = [0.75, 1.0, 1.25, 1.5, 2.0]
        .into_iter()
        .map(|s| (format!("{s}×"), (app.now.speed - s).abs() < 0.01, Msg::Speed(s)))
        .collect();
    let sleeps: Vec<_> = [0, 15, 30, 45, 60, 90]
        .into_iter()
        .map(|m| {
            let name = if m == 0 { "Off".into() } else { format!("{m} min") };
            (name, app.now.sleep == m, Msg::Sleep(m))
        })
        .collect();
    let level = row![
        ui.text("Even out loudness").size(BODY),
        space::horizontal(),
        ui.toggle(app.now.level, Some(Msg::Level(!app.now.level)), false),
    ]
    .align_y(Alignment::Center);
    let all = column![
        ui.muted("Equalizer").size(SMALL),
        choices(ui, &presets),
        bands(app, ui),
        level,
        ui.muted("Speed").size(SMALL),
        choices(ui, &speeds),
        ui.muted("Stop playing after").size(SMALL),
        choices(ui, &sleeps),
    ]
    .spacing(12)
    .padding([8, 16]);
    let body = ui.scroll(all).height(Length::Fill);
    column![head(ui, "Sound", SidePanel::Sound, None), body].into()
}

pub fn panel<'a>(app: &'a MusicApp, ui: Ui, which: SidePanel, width: f32) -> Element<'a, Msg> {
    let body = match which {
        SidePanel::Queue => queue(app, ui, width),
        SidePanel::Sound => sound(app, ui),
    };
    container(body)
        .width(width)
        .height(Length::Fill)
        .style(move |_| container::Style {
            background: Some(ui.panel_fill().into()),
            ..container::Style::default()
        })
        .into()
}
