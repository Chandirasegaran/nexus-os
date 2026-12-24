//! Library views: sidebar, virtualized song/group lists, detail headers and sheets.

use super::{
    ARTIST, CARD_ROW_H, DISC, GENRE, HEART, MORE, PLAYLIST, RECENT, ROW_H, S4, S8, S12, S16, S24,
    SIDEBAR_W, T_BODY, T_SMALL, T_SUB, T_TITLE, cover_box, ellipsize, empty_state, shaping,
};
use crate::app::{Detail, Msg, MusicApp, Section, Sheet};
use crate::keys::{SEARCH_ID, SHEET_INPUT_ID};
use iced::widget::{Id, Space, column, container, row, scrollable, sensor, text};
use iced::{Alignment, Element, Length, Padding};
use nexus_app::{Cx, Kind, search};
use nexus_music::library::{Group, Track};
use nexus_music::model::{self, Sort};
use nexus_music::playlist;
use nexus_ui::{Ui, bold, glyph, mono, ui_font};
use std::path::PathBuf;

pub const LIST_ID: &str = "nexus-music-list";

pub fn page<'a>(app: &'a MusicApp, cx: &'a Cx<Msg>, narrow: bool) -> Element<'a, Msg> {
    let ui = cx.ui;
    let main_col = column![header(app, cx, narrow), content(app, cx, narrow)]
        .width(Length::Fill)
        .height(Length::Fill);
    if narrow {
        return column![narrow_nav(app, ui), main_col]
            .width(Length::Fill)
            .height(Length::Fill)
            .into();
    }
    row![
        sidebar(app, ui),
        container(main_col).width(Length::Fill).height(Length::Fill)
    ]
    .width(Length::Fill)
    .height(Length::Fill)
    .into()
}

fn nav_items() -> [(&'static str, &'static str, Section); 7] {
    [
        ("Recently added", RECENT, Section::Recent),
        ("Songs", glyph::AUDIO, Section::Songs),
        ("Albums", DISC, Section::Albums),
        ("Artists", ARTIST, Section::Artists),
        ("Genres", GENRE, Section::Genres),
        ("Folders", glyph::FOLDER, Section::Folders),
        ("Favourites", HEART, Section::Favourites),
    ]
}

fn sidebar<'a>(app: &'a MusicApp, ui: Ui) -> Element<'a, Msg> {
    let box_search = search(ui, SEARCH_ID, "Search music", &app.query, Msg::Query)
        .size(T_BODY)
        .padding([S8, S12]);
    let mut nav = column![container(box_search).padding(Padding::ZERO.bottom(S8))].spacing(2);
    for (label, icon, sec) in nav_items() {
        let on = app.query.is_empty() && app.section == sec;
        let line = row![
            glyph::line(icon, 16.0, if on { ui.on_accent() } else { ui.ink() }),
            text(label).size(T_BODY).wrapping(text::Wrapping::None),
        ]
        .spacing(S8)
        .align_y(Alignment::Center);
        nav = nav.push(ui.row_button(line, Some(Msg::Section(sec)), on, false).height(36));
    }
    let pl_head = row![
        text("Playlists")
            .size(T_SMALL)
            .font(bold())
            .color(ui.mute())
            .width(Length::Fill),
        ui.icon_button(
            glyph::line(glyph::PLUS, 16.0, ui.ink()),
            Some(Msg::NewPlaylist(None)),
            false,
            false,
        )
        .width(28)
        .height(28),
    ]
    .padding(Padding::ZERO.top(S12).left(S12).right(S4))
    .align_y(Alignment::Center);
    nav = nav.push(pl_head);
    for path in &app.lib.playlists {
        let on = app.query.is_empty() && app.section == Section::Playlist(path.clone());
        let name = ellipsize(&playlist::name(path), T_BODY, ui_font(), SIDEBAR_W - 56.0);
        let line = row![
            glyph::line(PLAYLIST, 16.0, if on { ui.on_accent() } else { ui.ink() }),
            text(name.clone())
                .size(T_BODY)
                .shaping(shaping(&name))
                .wrapping(text::Wrapping::None),
        ]
        .spacing(S8)
        .align_y(Alignment::Center);
        nav = nav.push(
            ui.row_button(line, Some(Msg::Section(Section::Playlist(path.clone()))), on, false)
                .height(36),
        );
    }
    let footer = ui.row_button(
        row![
            glyph::line(glyph::FOLDER, 16.0, ui.mute()),
            text("Folders…").size(T_BODY).color(ui.mute()),
        ]
        .spacing(S8)
        .align_y(Alignment::Center),
        Some(Msg::FolderMenu),
        false,
        false,
    );
    container(
        column![
            ui.scroll(nav.padding([S12, S8])).height(Length::Fill),
            container(footer).padding([S8, S8]),
        ]
        .height(Length::Fill),
    )
    .width(SIDEBAR_W)
    .height(Length::Fill)
    .style(move |_| container::Style {
        background: Some(ui.panel_fill().into()),
        ..container::Style::default()
    })
    .into()
}

fn narrow_nav<'a>(app: &'a MusicApp, ui: Ui) -> Element<'a, Msg> {
    let top = row![
        search(ui, SEARCH_ID, "Search music", &app.query, Msg::Query)
            .size(T_BODY)
            .padding([S8, S12])
            .width(Length::Fill),
        ui.icon_button(
            glyph::line(glyph::PLUS, 16.0, ui.ink()),
            Some(Msg::NewPlaylist(None)),
            false,
            false,
        ),
        ui.icon_button(
            glyph::line(glyph::FOLDER, 16.0, ui.ink()),
            Some(Msg::FolderMenu),
            false,
            false,
        ),
    ]
    .spacing(S8)
    .align_y(Alignment::Center);
    let mut tabs = row![].spacing(S4);
    for (label, _, sec) in nav_items() {
        let on = app.query.is_empty() && app.section == sec;
        tabs = tabs.push(
            ui.button(
                label,
                if on { Kind::Solid } else { Kind::Plain },
                Some(Msg::Section(sec)),
                false,
            )
            .height(32),
        );
    }
    for p in &app.lib.playlists {
        let on = app.query.is_empty() && app.section == Section::Playlist(p.clone());
        let name = ellipsize(&playlist::name(p), T_BODY, ui_font(), 140.0);
        tabs = tabs.push(
            ui.button(
                name,
                if on { Kind::Solid } else { Kind::Plain },
                Some(Msg::Section(Section::Playlist(p.clone()))),
                false,
            )
            .height(32),
        );
    }
    let strip = scrollable(tabs).direction(scrollable::Direction::Horizontal(
        scrollable::Scrollbar::new().width(4).scroller_width(4),
    ));
    container(column![top, strip].spacing(S8))
        .padding([S8, S16])
        .width(Length::Fill)
        .style(move |_| container::Style {
            background: Some(ui.panel_fill().into()),
            ..container::Style::default()
        })
        .into()
}

fn header_meta(app: &MusicApp) -> (String, String, bool, bool) {
    if !app.query.trim().is_empty() {
        return (
            "Search results".into(),
            model::song_summary(&app.lib.tracks, &app.shown_tracks),
            false,
            !app.shown_tracks.is_empty(),
        );
    }
    if let Some(g) = app.active_group() {
        let sub = match &app.detail {
            Some(Detail::Album(_)) => format!(
                "{} · {}",
                g.sub,
                model::song_summary(&app.lib.tracks, &app.shown_tracks)
            ),
            _ => model::song_summary(&app.lib.tracks, &app.shown_tracks),
        };
        return (g.name.clone(), sub, true, !app.shown_tracks.is_empty());
    }
    match &app.section {
        Section::Recent => (
            "Recently added".into(),
            model::song_summary(&app.lib.tracks, &app.shown_tracks),
            false,
            !app.shown_tracks.is_empty(),
        ),
        Section::Songs => (
            "Songs".into(),
            model::song_summary(&app.lib.tracks, &app.shown_tracks),
            false,
            !app.shown_tracks.is_empty(),
        ),
        Section::Albums => (
            "Albums".into(),
            format!("{} albums", app.lib.albums.len()),
            false,
            false,
        ),
        Section::Artists => (
            "Artists".into(),
            format!("{} artists", app.lib.artists.len()),
            false,
            false,
        ),
        Section::Genres => (
            "Genres".into(),
            format!("{} genres", app.lib.genres.len()),
            false,
            false,
        ),
        Section::Folders => (
            "Folders".into(),
            format!("{} folders", app.lib.folders.len()),
            false,
            false,
        ),
        Section::Favourites => (
            "Favourites".into(),
            model::song_summary(&app.lib.tracks, &app.shown_tracks),
            false,
            !app.shown_tracks.is_empty(),
        ),
        Section::Playlist(p) => (
            playlist::name(p),
            model::song_summary(&app.lib.tracks, &app.shown_tracks),
            false,
            !app.shown_tracks.is_empty(),
        ),
    }
}

fn header<'a>(app: &'a MusicApp, cx: &'a Cx<Msg>, narrow: bool) -> Element<'a, Msg> {
    let ui = cx.ui;
    let pad = if narrow { S16 } else { S24 };
    let (title, sub, has_back, playable) = header_meta(app);
    let room = (app.view_w - pad * 2.0 - if has_back { 44.0 } else { 0.0 }).max(120.0);
    let title = ellipsize(&title, T_TITLE, bold(), room);
    let mut top = row![].spacing(S12).align_y(Alignment::Center);
    if has_back {
        top = top.push(ui.icon_button(
            glyph::line(glyph::CHEVRON_LEFT, 18.0, ui.ink()),
            Some(Msg::BackDetail),
            false,
            false,
        ));
    }
    if matches!(app.detail, Some(Detail::Album(_)))
        && let Some(g) = app.active_group()
        && let Some(&idx) = g.songs.first()
        && let Some(t) = app.lib.tracks.get(idx as usize)
    {
        let cov = app.covers.get(&t.path, t.mtime);
        top = top.push(cover_box(ui, cov, 72.0, S8));
    }
    let meta = column![
        text(title.clone())
            .size(T_TITLE)
            .font(bold())
            .color(ui.ink())
            .shaping(shaping(&title))
            .wrapping(text::Wrapping::None),
        text(sub.clone())
            .size(T_SMALL)
            .color(ui.mute())
            .shaping(shaping(&sub))
            .wrapping(text::Wrapping::None),
    ]
    .spacing(S4)
    .width(Length::Fill);
    top = top.push(meta);

    let mut actions = row![].spacing(S8).align_y(Alignment::Center);
    if playable {
        actions = actions.push(ui.button("Play", Kind::Solid, Some(Msg::PlayAll(false)), false));
        actions = actions.push(ui.button("Shuffle", Kind::Plain, Some(Msg::PlayAll(true)), false));
    }
    if let Section::Playlist(p) = &app.section
        && app.query.is_empty()
        && app.detail.is_none()
    {
        actions = actions.push(ui.button(
            "Rename",
            Kind::Plain,
            Some(Msg::RenamePlaylistPrompt(p.clone())),
            false,
        ));
        actions = actions.push(ui.button(
            "Delete",
            Kind::Plain,
            Some(Msg::DeletePlaylistPrompt(p.clone())),
            false,
        ));
    }
    if app.section == Section::Folders && app.detail.is_none() && app.query.is_empty() {
        actions = actions.push(ui.button(
            "Add folder…",
            Kind::Plain,
            Some(Msg::OpenAddFolder),
            false,
        ));
    }
    container(column![top, actions].spacing(S12))
        .padding(Padding::ZERO.top(S16).bottom(S12).left(pad).right(pad))
        .width(Length::Fill)
        .into()
}

fn content<'a>(app: &'a MusicApp, cx: &'a Cx<Msg>, narrow: bool) -> Element<'a, Msg> {
    let ui = cx.ui;
    let pad = if narrow { S16 } else { S24 };
    let body: Element<'a, Msg> = if app.query.is_empty() && app.detail.is_none() {
        match app.section {
            Section::Albums => group_list(app, ui, &app.lib.albums, DetailKind::Album, pad),
            Section::Artists => group_list(app, ui, &app.lib.artists, DetailKind::Artist, pad),
            Section::Genres => group_list(app, ui, &app.lib.genres, DetailKind::Genre, pad),
            Section::Folders => group_list(app, ui, &app.lib.folders, DetailKind::Folder, pad),
            _ => track_list(app, ui, pad),
        }
    } else {
        track_list(app, ui, pad)
    };
    sensor(container(body).width(Length::Fill).height(Length::Fill))
        .on_show(|s| Msg::ListResized(s.width, s.height))
        .on_resize(|s| Msg::ListResized(s.width, s.height))
        .into()
}

#[derive(Clone, Copy)]
enum DetailKind {
    Album,
    Artist,
    Genre,
    Folder,
}

fn group_list<'a>(
    app: &'a MusicApp,
    ui: Ui,
    groups: &'a [Group],
    kind: DetailKind,
    pad: f32,
) -> Element<'a, Msg> {
    if groups.is_empty() {
        return empty_state(
            ui,
            "No music found in your Music folder yet.",
            "Add folder…",
            Msg::OpenAddFolder,
        );
    }
    let (range, above, below) =
        model::visible_rows(app.scroll_y, app.view_h, CARD_ROW_H, groups.len());
    let mut col = column![Space::new().height(above)];
    let text_room = (app.view_w - pad * 2.0 - 170.0).max(80.0);
    for (offset, g) in groups[range.clone()].iter().enumerate() {
        let idx = range.start + offset;
        let focused = app.list_focus == Some(idx);
        let detail = match kind {
            DetailKind::Album => Detail::Album(g.key.clone()),
            DetailKind::Artist => Detail::Artist(g.key.clone()),
            DetailKind::Genre => Detail::Genre(g.key.clone()),
            DetailKind::Folder => Detail::Folder(g.key.clone()),
        };
        let thumb: Element<'a, Msg> = match kind {
            DetailKind::Album => {
                let cov = g
                    .songs
                    .first()
                    .and_then(|&i| app.lib.tracks.get(i as usize))
                    .and_then(|t| app.covers.get(&t.path, t.mtime));
                cover_box(ui, cov, 40.0, S4)
            }
            DetailKind::Artist => ui.well(container(glyph::line(ARTIST, 18.0, ui.mute())).center(Length::Fill), S8).width(40).height(40).into(),
            DetailKind::Genre => ui.well(container(glyph::line(GENRE, 18.0, ui.mute())).center(Length::Fill), S8).width(40).height(40).into(),
            DetailKind::Folder => ui.well(container(glyph::line(glyph::FOLDER, 18.0, ui.mute())).center(Length::Fill), S8).width(40).height(40).into(),
        };
        let name = ellipsize(&g.name, T_BODY, bold(), text_room);
        let sub = ellipsize(&g.sub, T_SMALL, ui_font(), text_room);
        let count = if g.songs.len() == 1 {
            "1 song".to_owned()
        } else {
            format!("{} songs", g.songs.len())
        };
        let line = row![
            thumb,
            column![
                text(name.clone())
                    .size(T_BODY)
                    .font(bold())
                    .color(ui.ink())
                    .shaping(shaping(&name))
                    .wrapping(text::Wrapping::None),
                text(sub.clone())
                    .size(T_SMALL)
                    .color(ui.mute())
                    .shaping(shaping(&sub))
                    .wrapping(text::Wrapping::None),
            ]
            .spacing(S4)
            .width(Length::Fill),
            text(count).size(T_SMALL).font(mono()).color(ui.mute()),
            glyph::line(glyph::CHEVRON_RIGHT, 16.0, ui.mute()),
        ]
        .spacing(S12)
        .align_y(Alignment::Center);
        col = col.push(
            ui.row_button(line, Some(Msg::OpenDetail(detail)), false, focused)
                .height(CARD_ROW_H),
        );
    }
    col = col.push(Space::new().height(below));
    ui.scroll(container(col).padding([0.0, pad]).width(Length::Fill))
        .id(Id::new(LIST_ID))
        .height(Length::Fill)
        .on_scroll(|v| Msg::Scrolled(v.absolute_offset().y, v.bounds().height))
        .into()
}

fn track_list<'a>(app: &'a MusicApp, ui: Ui, pad: f32) -> Element<'a, Msg> {
    if app.shown_tracks.is_empty() {
        return empty_tracks_view(app, ui);
    }
    let avail = (app.view_w - pad * 2.0).max(200.0);
    let show_artist = avail >= 480.0;
    let show_album = avail >= 660.0;
    let show_no = matches!(app.detail, Some(Detail::Album(_)));
    let head = track_headers(app, ui, pad, show_no, show_artist, show_album);

    let (range, above, below) =
        model::visible_rows(app.scroll_y, app.view_h, ROW_H, app.shown_tracks.len());
    let mut rows = column![Space::new().height(above)];
    for (offset, &track_idx) in app.shown_tracks[range.clone()].iter().enumerate() {
        let row_idx = range.start + offset;
        if let Some(t) = app.lib.tracks.get(track_idx as usize) {
            rows = rows.push(song_row(
                app,
                ui,
                t,
                row_idx,
                avail,
                show_no,
                show_artist,
                show_album,
            ));
        }
    }
    rows = rows.push(Space::new().height(below));
    column![
        head,
        ui.rule(),
        ui.scroll(container(rows).padding([0.0, pad]).width(Length::Fill))
            .id(Id::new(LIST_ID))
            .height(Length::Fill)
            .on_scroll(|v| Msg::Scrolled(v.absolute_offset().y, v.bounds().height)),
    ]
    .height(Length::Fill)
    .into()
}

fn empty_tracks_view<'a>(app: &'a MusicApp, ui: Ui) -> Element<'a, Msg> {
    if !app.query.trim().is_empty() {
        return empty_state(
            ui,
            "No songs match your search.",
            "Clear search",
            Msg::Query(String::new()),
        );
    }
    match &app.section {
        Section::Favourites => empty_state(
            ui,
            "Press the heart beside a song to keep it here.",
            "Browse songs",
            Msg::Section(Section::Songs),
        ),
        Section::Playlist(_) => empty_state(
            ui,
            "This playlist has no songs yet.",
            "Browse songs",
            Msg::Section(Section::Songs),
        ),
        _ => empty_state(
            ui,
            if app.lib.reading {
                "Looking through your Music folder…"
            } else {
                "No music in your Music folder yet."
            },
            "Add folder…",
            Msg::OpenAddFolder,
        ),
    }
}

fn track_headers<'a>(
    app: &'a MusicApp,
    ui: Ui,
    pad: f32,
    show_no: bool,
    show_artist: bool,
    show_album: bool,
) -> Element<'a, Msg> {
    let sort_btn = |label: &'static str, col: Sort| {
        let arrow = match app.sort {
            Some((c, true)) if c == col => " ↑",
            Some((c, false)) if c == col => " ↓",
            _ => "",
        };
        ui.tile_button(
            container(text(format!("{label}{arrow}")).size(T_SMALL).color(ui.mute()))
                .center_y(Length::Fill)
                .padding([0, S4]),
            Some(Msg::SortBy(col)),
            false,
            false,
        )
        .height(28)
    };
    let mut r = row![Space::new().width(36)].spacing(S8).align_y(Alignment::Center);
    if show_no {
        r = r.push(
            container(text("#").size(T_SMALL).font(mono()).color(ui.mute()))
                .width(28)
                .align_x(Alignment::End),
        );
    }
    r = r.push(container(sort_btn("Title", Sort::Title)).width(Length::FillPortion(3)));
    if show_artist {
        r = r.push(container(sort_btn("Artist", Sort::Artist)).width(Length::FillPortion(2)));
    }
    if show_album {
        r = r.push(container(sort_btn("Album", Sort::Album)).width(Length::FillPortion(2)));
    }
    r = r.push(
        container(sort_btn("Time", Sort::Time))
            .width(56)
            .align_x(Alignment::End),
    );
    r = r.push(Space::new().width(76));
    container(r).padding([0.0, pad]).height(32).into()
}

#[allow(clippy::too_many_arguments)]
fn song_row<'a>(
    app: &'a MusicApp,
    ui: Ui,
    t: &'a Track,
    row_idx: usize,
    avail: f32,
    show_no: bool,
    show_artist: bool,
    show_album: bool,
) -> Element<'a, Msg> {
    let active = app.now.track.as_ref().is_some_and(|c| c.path == t.path);
    let playing = active && app.now.playing;
    let liked = app.favourites.contains(&t.path);
    let focused = app.list_focus == Some(row_idx);

    let fixed = 36.0 + 56.0 + 76.0 + if show_no { 36.0 } else { 0.0 } + S8 * 5.0;
    let flex = (avail - fixed).max(90.0);
    let portions = 3 + if show_artist { 2 } else { 0 } + if show_album { 2 } else { 0 };
    let title_w = flex * 3.0 / portions as f32;
    let sub_w = flex * 2.0 / portions as f32;

    let title = ellipsize(&t.title, T_BODY, if active { bold() } else { ui_font() }, title_w);
    let title_widget = text(title.clone())
        .size(T_BODY)
        .font(if active { bold() } else { ui_font() })
        .color(if active { ui.accent() } else { ui.ink() })
        .shaping(shaping(&title))
        .wrapping(text::Wrapping::None);

    let tap_msg = if active { Msg::Toggle } else { Msg::PlayRow(row_idx) };
    let mut r = row![
        ui.icon_button(
            glyph::line(
                if playing { glyph::PAUSE } else { glyph::PLAY },
                16.0,
                if active { ui.accent() } else { ui.ink() },
            ),
            Some(tap_msg),
            false,
            false,
        )
        .width(36)
        .height(36),
    ]
    .spacing(S8)
    .align_y(Alignment::Center);

    if show_no {
        let num = if t.no > 0 { t.no.to_string() } else { "–".into() };
        r = r.push(
            container(text(num).size(T_SMALL).font(mono()).color(ui.mute()))
                .width(28)
                .align_x(Alignment::End),
        );
    }
    r = r.push(container(title_widget).width(Length::FillPortion(3)));
    if show_artist {
        let art = ellipsize(t.artist_name(), T_BODY, ui_font(), sub_w);
        r = r.push(
            container(
                text(art.clone())
                    .size(T_BODY)
                    .color(ui.mute())
                    .shaping(shaping(&art))
                    .wrapping(text::Wrapping::None),
            )
            .width(Length::FillPortion(2)),
        );
    }
    if show_album {
        let alb = ellipsize(t.album_name(), T_BODY, ui_font(), sub_w);
        r = r.push(
            container(
                text(alb.clone())
                    .size(T_BODY)
                    .color(ui.mute())
                    .shaping(shaping(&alb))
                    .wrapping(text::Wrapping::None),
            )
            .width(Length::FillPortion(2)),
        );
    }
    r = r.push(
        container(
            text(model::format_ms(t.ms))
                .size(T_SMALL)
                .font(mono())
                .color(ui.mute()),
        )
        .width(56)
        .align_x(Alignment::End),
    );
    r = r.push(
        row![
            ui.icon_button(
                glyph::line(HEART, 16.0, if liked { ui.accent() } else { ui.mute() }),
                Some(Msg::ToggleFavourite(t.path.clone())),
                liked,
                false,
            )
            .width(36)
            .height(36),
            ui.icon_button(
                glyph::line(MORE, 16.0, ui.mute()),
                Some(Msg::TrackMenu(t.path.clone())),
                false,
                false,
            )
            .width(36)
            .height(36),
        ]
        .spacing(S4),
    );
    ui.row_button(r, Some(Msg::PlayRow(row_idx)), false, focused)
        .height(ROW_H)
        .into()
}

pub fn sheet<'a>(app: &'a MusicApp, ui: Ui) -> Option<Element<'a, Msg>> {
    let card = match app.sheet.as_ref()? {
        Sheet::NewPlaylist { name, .. } => column![
            ui.heading("New playlist"),
            ui.text_field("Playlist name", name)
                .id(Id::new(SHEET_INPUT_ID))
                .on_input(Msg::SheetInput)
                .on_submit(Msg::CreatePlaylist),
            row![
                Space::new().width(Length::Fill),
                ui.button("Cancel", Kind::Plain, Some(Msg::CloseSheet), false),
                ui.button("Create", Kind::Solid, Some(Msg::CreatePlaylist), false),
            ]
            .spacing(S8),
        ],
        Sheet::RenamePlaylist { name, .. } => column![
            ui.heading("Rename playlist"),
            ui.text_field("Playlist name", name)
                .id(Id::new(SHEET_INPUT_ID))
                .on_input(Msg::SheetInput)
                .on_submit(Msg::RenamePlaylist),
            row![
                Space::new().width(Length::Fill),
                ui.button("Cancel", Kind::Plain, Some(Msg::CloseSheet), false),
                ui.button("Save", Kind::Solid, Some(Msg::RenamePlaylist), false),
            ]
            .spacing(S8),
        ],
        Sheet::DeletePlaylist { name, .. } => column![
            ui.heading("Delete playlist?"),
            ui.muted(format!("“{name}” will be removed. Your song files stay."))
                .size(T_BODY),
            row![
                Space::new().width(Length::Fill),
                ui.button("Cancel", Kind::Plain, Some(Msg::CloseSheet), false),
                ui.button("Delete", Kind::Solid, Some(Msg::ConfirmDeletePlaylist), false),
            ]
            .spacing(S8),
        ],
        Sheet::AddFolder { dir, entries } => {
            let mut list = column![].spacing(2);
            if let Some(up) = dir.parent() {
                list = list.push(
                    ui.row_button(
                        ui.muted("Up one folder").size(T_BODY),
                        Some(Msg::BrowseFolder(up.to_owned())),
                        false,
                        false,
                    )
                    .height(32),
                );
            }
            for f in entries {
                let label = MusicApp::folder_name(f);
                list = list.push(
                    ui.row_button(
                        text(label.clone()).size(T_BODY).shaping(shaping(&label)),
                        Some(Msg::BrowseFolder(f.clone())),
                        false,
                        false,
                    )
                    .height(32),
                );
            }
            column![
                ui.heading("Add folder"),
                ui.muted(dir.to_string_lossy().into_owned()).size(T_SMALL),
                container(ui.scroll(list)).height(240),
                row![
                    Space::new().width(Length::Fill),
                    ui.button("Cancel", Kind::Plain, Some(Msg::CloseSheet), false),
                    ui.button("Add this folder", Kind::Solid, Some(Msg::ChooseFolder), false),
                ]
                .spacing(S8),
            ]
        }
    };
    Some(ui.panel(card.spacing(S12).padding(S16), 16.0).width(380).into())
}
