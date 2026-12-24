//! The library page: a heading, then songs in a table or groups of them.

use super::{BIG, BODY, ROW_H, SMALL, empty, glyphs, grid, line, sidebar, tool};
use crate::app::{Msg, MusicApp, Section};
use iced::widget::{Id, Space, button, column, container, mouse_area, row, sensor, space, text};
use iced::{Alignment, Element, Length};
use nexus_app::Kind;
use nexus_music::library::Track;
use nexus_music::model::{self, Sort};
use nexus_ui::{Ui, glyph};

pub const LIST_ID: &str = "nexus-music-list";
const LEAD: f32 = 24.0;
const TIME: f32 = 56.0;
const MORE: f32 = 36.0;

/// Widths of title, artist and album; 0 leaves a column out.
#[derive(Clone, Copy)]
struct Columns {
    title: f32,
    artist: f32,
    album: f32,
}

fn columns(width: f32) -> Columns {
    // Edges, the lead, the time, the menu button and the gaps.
    let free = (width - LEAD - TIME - MORE - 80.0).max(80.0);
    let (title, artist, album) = if width >= 620.0 {
        (0.42, 0.29, 0.29)
    } else if width >= 420.0 {
        (0.58, 0.42, 0.0)
    } else {
        (1.0, 0.0, 0.0)
    };
    Columns { title: free * title, artist: free * artist, album: free * album }
}

fn title_of(app: &MusicApp) -> String {
    if !app.query.trim().is_empty() {
        "Results".into()
    } else if let Some(g) = app.active_group() {
        g.name.clone()
    } else {
        app.section.name()
    }
}

fn summary(app: &MusicApp) -> String {
    match app.groups() {
        Some(g) => format!("{} in all", g.len()),
        None => model::song_summary(&app.lib.tracks, &app.shown_tracks),
    }
}

fn heading<'a>(app: &'a MusicApp, ui: Ui, width: f32, places: bool) -> Element<'a, Msg> {
    let mut all = row![].spacing(8).align_y(Alignment::Center);
    if app.detail.is_some() && app.query.is_empty() {
        all = all.push(tool(ui, glyph::CHEVRON_LEFT, "Back", false, Some(Msg::BackDetail)));
    }
    if let Some(g) = app.active_group().filter(|_| width >= 420.0 && app.query.is_empty()) {
        all = all.push(super::cover(ui, app.group_cover(g), 56.0));
    }
    let room = (width - 300.0).max(100.0);
    let name = column![
        line(&title_of(app), room, BIG, ui.ink()).font(nexus_ui::bold()),
        ui.muted(summary(app)).size(SMALL),
    ];
    all = all.push(container(name).width(Length::Fill).clip(true));
    all = heading_actions(app, ui, all);
    if !places {
        let more = tool(ui, glyph::CHEVRON_DOWN, "Other places", false, Some(Msg::SectionMenu));
        all = all.push(more);
    }
    container(all).padding([0, 16]).height(64).center_y(64).into()
}

fn heading_actions<'a>(app: &'a MusicApp, ui: Ui, mut all: iced::widget::Row<'a, Msg>) -> iced::widget::Row<'a, Msg> {
    if let Section::Playlist(p) = &app.section
        && app.query.is_empty()
        && app.detail.is_none()
    {
        let rename = Msg::RenamePlaylistPrompt(p.clone());
        let delete = Msg::DeletePlaylistPrompt(p.clone());
        all = all.push(tool(ui, glyphs::PENCIL, "Rename playlist", false, Some(rename)));
        all = all.push(tool(ui, glyph::TRASH, "Delete playlist", false, Some(delete)));
    }
    if app.section == Section::Folders && app.query.is_empty() && app.detail.is_none() {
        all = all.push(ui.button("Folders", Kind::Plain, Some(Msg::FolderMenu), false));
    }
    if app.groups().is_none() && !app.shown_tracks.is_empty() {
        all = all.push(ui.button("Play", Kind::Raised, Some(Msg::PlayAll(false)), false));
        let shuffle = Some(Msg::PlayAll(true));
        all = all.push(tool(ui, glyph::SHUFFLE, "Play shuffled", false, shuffle));
    }
    all
}

fn column_head<'a>(app: &MusicApp, ui: Ui, label: &str, sort: Sort, width: f32) -> Element<'a, Msg> {
    let arrow = match app.sort {
        Some((s, true)) if s == sort => " ↑",
        Some((s, false)) if s == sort => " ↓",
        _ => "",
    };
    let words = text(format!("{label}{arrow}"))
        .size(SMALL)
        .color(ui.mute())
        .width(Length::Fill);
    let words = if sort == Sort::Time { words.align_x(Alignment::End) } else { words };
    button(words)
        .padding(0)
        .width(width)
        .on_press(Msg::SortBy(sort))
        .style(|_, _| button::Style::default())
        .into()
}

fn table_head<'a>(app: &MusicApp, ui: Ui, c: Columns) -> Element<'a, Msg> {
    let mut all = row![Space::new().width(LEAD)].spacing(8);
    all = all.push(column_head(app, ui, "Title", Sort::Title, c.title));
    if c.artist > 0.0 {
        all = all.push(column_head(app, ui, "Artist", Sort::Artist, c.artist));
    }
    if c.album > 0.0 {
        all = all.push(column_head(app, ui, "Album", Sort::Album, c.album));
    }
    all = all.push(space::horizontal());
    all = all.push(column_head(app, ui, "Time", Sort::Time, TIME));
    all = all.push(Space::new().width(MORE));
    container(all).padding([4, 20]).into()
}

fn song<'a>(app: &MusicApp, ui: Ui, at: usize, t: &Track, c: Columns) -> Element<'a, Msg> {
    let current = app.now.track.as_ref().is_some_and(|n| n.path == t.path);
    let lead: Element<'a, Msg> = if current {
        let sign = if app.now.playing { glyph::PLAY } else { glyph::PAUSE };
        ui.symbol(sign, 16.0)
    } else {
        Space::new().into()
    };
    let font = if current { nexus_ui::bold() } else { nexus_ui::ui_font() };
    let mut cells = row![container(lead).width(LEAD)].spacing(8).align_y(Alignment::Center);
    let title = line(&t.title, c.title, BODY, ui.ink()).font(font);
    cells = cells.push(container(title).width(c.title).clip(true));
    for (width, words) in [(c.artist, t.artist_name()), (c.album, t.album_name())] {
        if width > 0.0 {
            let cell = line(words, width, BODY, ui.mute());
            cells = cells.push(container(cell).width(width).clip(true));
        }
    }
    cells = cells.push(space::horizontal());
    let time = ui.muted(model::format_ms(t.ms)).size(SMALL);
    cells = cells.push(container(time).width(TIME).align_x(Alignment::End));
    let open = ui.row_button(cells, Some(Msg::PlayRow(at)), false, app.list_focus == Some(at));
    let menu = Msg::TrackMenu(t.path.clone());
    let all = row![
        mouse_area(open).on_right_press(menu.clone()),
        tool(ui, glyphs::MORE, "More", false, Some(menu)),
    ]
    .align_y(Alignment::Center);
    container(all).padding([0, 8]).height(ROW_H).into()
}

/// Only the rows on screen are made.
pub fn virtual_rows<'a>(
    scroll: f32,
    height: f32,
    count: usize,
    make: impl Fn(usize) -> Element<'a, Msg>,
) -> iced::widget::Column<'a, Msg> {
    let (seen, above, below) = model::visible_rows(scroll, height, ROW_H, count);
    let mut list = column![Space::new().height(above)];
    for i in seen {
        list = list.push(make(i));
    }
    list.push(Space::new().height(below))
}

fn scrolled<'a>(ui: Ui, content: impl Into<Element<'a, Msg>>) -> Element<'a, Msg> {
    let list = ui
        .scroll(content)
        .id(Id::new(LIST_ID))
        .width(Length::Fill)
        .height(Length::Fill)
        .on_scroll(|v| Msg::Scrolled(v.absolute_offset().y, v.bounds().height));
    sensor(list)
        .on_show(|s| Msg::ListResized(s.width, s.height))
        .on_resize(|s| Msg::ListResized(s.width, s.height))
        .into()
}

fn groups<'a>(app: &'a MusicApp, ui: Ui, width: f32) -> Element<'a, Msg> {
    let all = app.groups().unwrap_or_default();
    let rows = virtual_rows(app.scroll_y, app.view_h, all.len(), |i| {
        let g = &all[i];
        let cells = row![
            container(line(&g.name, width * 0.55, BODY, ui.ink())).width(Length::Fill).clip(true),
            line(&g.sub, width * 0.3, SMALL, ui.mute()),
        ]
        .spacing(8)
        .align_y(Alignment::Center);
        let open = Msg::OpenDetail(app.detail_of(g.key.clone()));
        let row = ui.row_button(cells, Some(open), false, app.list_focus == Some(i));
        container(row).padding([0, 8]).height(ROW_H).into()
    });
    scrolled(ui, rows)
}

fn nothing<'a>(app: &MusicApp, ui: Ui) -> Element<'a, Msg> {
    let to_songs = Some(("Show all songs", Msg::Section(Section::Songs)));
    let (words, action) = if app.lib.tracks.is_empty() && app.lib.reading {
        ("Looking for music…".into(), None)
    } else if app.lib.tracks.is_empty() {
        let words = "No music yet. Put songs in your Music folder, or add another folder.";
        (words.into(), Some(("Add folder", Msg::OpenAddFolder)))
    } else if !app.query.trim().is_empty() {
        let words = format!("No song matches “{}”.", app.query.trim());
        (words, Some(("Clear search", Msg::Query(String::new()))))
    } else {
        let words = match app.section {
            Section::Favourites => "No favourites yet. Add one from a song's menu.",
            Section::Playlist(_) => "This playlist is empty. Add songs from their menu.",
            _ => "Nothing here.",
        };
        (words.into(), to_songs)
    };
    empty(ui, words, action)
}

fn songs<'a>(app: &'a MusicApp, ui: Ui, width: f32) -> Element<'a, Msg> {
    let c = columns(width);
    let rows = virtual_rows(app.scroll_y, app.view_h, app.shown_tracks.len(), |i| {
        match app.lib.tracks.get(app.shown_tracks[i] as usize) {
            Some(t) => song(app, ui, i, t, c),
            None => Space::new().height(ROW_H).into(),
        }
    });
    column![table_head(app, ui, c), ui.rule(), scrolled(ui, rows)].into()
}

pub fn page<'a>(app: &'a MusicApp, ui: Ui, width: f32, places: bool) -> Element<'a, Msg> {
    let body = if app.groups().is_some_and(<[_]>::is_empty)
        || (app.groups().is_none() && app.shown_tracks.is_empty())
    {
        nothing(app, ui)
    } else if grid::is_grid(app) {
        scrolled(ui, grid::albums(app, ui))
    } else if app.groups().is_some() {
        groups(app, ui, width)
    } else {
        songs(app, ui, width)
    };
    let mut all = column![];
    if !places {
        all = all.push(container(sidebar::search(app, ui)).padding([8, 16]));
    }
    all.push(heading(app, ui, width, places)).push(body).into()
}
