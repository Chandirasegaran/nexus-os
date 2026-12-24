//! Views for `nexus-portal-files`: sidebar places, navigation bar, file list/grid,
//! empty states, bottom controls, and new-folder modal.

use crate::app::{Msg, NEW_FOLDER_ID, PATH_ID, PickerApp, SAVE_NAME_ID, SEARCH_ID};
use crate::draw;
use crate::fileview::FileView;
use crate::keys::Control;
use crate::kinds;
use crate::model::{Crumb, Location};
use crate::store::{PlaceIcon, PlaceItem, PlaceTarget, ViewMode};
use iced::widget::{Space, column, container, mouse_area, row, text};
use iced::{Alignment, Border, Element, Length};
use nexus_app::Cx;
use nexus_portal::picker::{Choice, PickerMode};
use nexus_ui::{Kind, Ui, glyph};

/// Wide enough for "Save as type"; the fields after the labels share an edge.
const LABEL: f32 = 96.0;

const UP: &str = "M12 19V5M6 11l6-6 6 6";
const RELOAD: &str = "M19 12a7 7 0 1 1-2.500-5.400M17 3v4h-4";
const HOME_ICON: &str = "M4 11l8-7 8 7M6 10v10h12V10";
const DOWNLOAD_ICON: &str = "M12 4v11M7 11l5 5 5-5M5 20h14";
const VIDEO_ICON: &str = "M4 6h12v12H4zM16 10l5-3v10l-5-3";
const CLOCK_ICON: &str = "M12 3a9 9 0 1 0 .01 0zM12 7v5l3.500 2";
const DRIVE_ICON: &str = "M5 5h14v14H5zM8 16h2";
const LIST_ICON: &str = "M4 7h16M4 12h16M4 17h16";

fn place_glyph(icon: PlaceIcon) -> &'static str {
    match icon {
        PlaceIcon::Home => HOME_ICON,
        PlaceIcon::Documents => glyph::TEXT,
        PlaceIcon::Downloads => DOWNLOAD_ICON,
        PlaceIcon::Music => glyph::AUDIO,
        PlaceIcon::Pictures => glyph::IMAGE,
        PlaceIcon::Videos => VIDEO_ICON,
        PlaceIcon::Recent => CLOCK_ICON,
        PlaceIcon::System => glyph::MONITOR,
        PlaceIcon::Drive => DRIVE_ICON,
        PlaceIcon::Network => glyph::GLOBE,
    }
}

fn place_selected(place: &PlaceItem, loc: &Location) -> bool {
    match (&place.target, loc) {
        (PlaceTarget::Recent, Location::Recent) => true,
        (PlaceTarget::Folder(a), Location::Folder(b)) => a == b,
        _ => false,
    }
}

pub fn title_buttons(app: &PickerApp) -> Vec<nexus_app::BarButton<Msg>> {
    let grid = app.prefs.view == ViewMode::Grid;
    let mut all = vec![
        nexus_app::BarButton {
            glyph: if grid { LIST_ICON } else { glyph::OVERVIEW },
            label: if grid { "List view" } else { "Grid view" },
            on: grid,
            message: Msg::ToggleView,
        },
        nexus_app::BarButton {
            glyph: glyph::EYE,
            label: "Show hidden files",
            on: app.model.hidden,
            message: Msg::ToggleHidden,
        },
    ];
    if app.makes_folders() {
        all.push(nexus_app::BarButton {
            glyph: glyph::PLUS,
            label: "New folder",
            on: false,
            message: Msg::OpenNewFolder,
        });
    }
    all
}

pub fn main_view<'a>(app: &'a PickerApp, cx: &'a Cx<Msg>) -> Element<'a, Msg> {
    let ui = cx.ui;
    let mut body = row![].height(Length::Fill);
    if cx.size.width >= 540.0 {
        body = body.push(sidebar(app, ui)).push(v_rule(ui));
    }
    body = body.push(content_area(app, cx));
    column![
        nav_bar(app, cx),
        ui.rule(),
        body,
        ui.rule(),
        bottom_bar(app, cx),
    ]
    .width(Length::Fill)
    .height(Length::Fill)
    .into()
}

fn v_rule<'a>(ui: Ui) -> Element<'a, Msg> {
    let line = ui.line();
    container(Space::new().width(1).height(Length::Fill))
        .style(move |_| container::Style {
            background: Some(line.into()),
            ..container::Style::default()
        })
        .into()
}

fn sidebar<'a>(app: &'a PickerApp, ui: Ui) -> Element<'a, Msg> {
    let (places, loc, at) = (&app.places, &app.model.location, app.control());
    let mut col = column![].spacing(4).padding([8, 8]);
    for (i, place) in places.iter().enumerate() {
        if place.separator_above {
            col = col.push(container(ui.rule()).padding([4, 4]));
        }
        let active = place_selected(place, loc);
        let label = draw::fitted(&place.label, 13.0, 112.0, 1);
        let line = row![
            glyph::line(place_glyph(place.icon), 16.0, ui.ink()),
            text(label)
                .size(13)
                .wrapping(text::Wrapping::None)
                .color(ui.ink()),
        ]
        .spacing(8)
        .align_y(Alignment::Center);
        let btn = ui
            .tile_button(
                container(line).center_y(Length::Fill).padding([0, 8]),
                Some(Msg::Place(i)),
                false,
                at == Some(Control::Place(i)),
            )
            .width(Length::Fill)
            .height(32);
        let row_el: Element<'a, Msg> = if active {
            let fill = ui.line();
            container(btn)
                .style(move |_| container::Style {
                    background: Some(fill.into()),
                    border: Border {
                        radius: 8.0.into(),
                        ..Border::default()
                    },
                    ..container::Style::default()
                })
                .into()
        } else {
            btn.into()
        };
        col = col.push(row_el);
    }
    container(ui.scroll(col))
        .width(168)
        .height(Length::Fill)
        .style(move |_| container::Style {
            background: Some(ui.panel_fill().into()),
            ..container::Style::default()
        })
        .into()
}

fn nav_button<'a>(
    ui: Ui,
    path: &'static str,
    msg: Option<Msg>,
    tip: &'static str,
) -> Element<'a, Msg> {
    let ink = if msg.is_some() {
        ui.ink()
    } else {
        ui.mute().scale_alpha(0.5)
    };
    let btn = ui
        .icon_button(glyph::line(path, 16.0, ink), msg, false, false)
        .width(32)
        .height(32);
    ui.tooltip(btn, tip)
}

fn nav_bar<'a>(app: &'a PickerApp, cx: &'a Cx<Msg>) -> Element<'a, Msg> {
    let ui = cx.ui;
    let m = &app.model;
    let back = (!m.back.is_empty()).then_some(Msg::Back);
    let forward = (!m.forward.is_empty()).then_some(Msg::Forward);
    let up = m
        .location
        .folder()
        .is_some_and(|d| d.parent().is_some())
        .then_some(Msg::Up);
    let search_w = (cx.size.width * 0.28).clamp(120.0, 220.0);
    let path_el = path_bar(app, ui, (cx.size.width - search_w - 170.0).max(80.0));
    let search = ui
        .text_field("Search", &app.search_text)
        .id(SEARCH_ID)
        .on_input(Msg::SearchTyped)
        .padding([6, 12])
        .size(13)
        .width(search_w);
    container(
        row![
            nav_button(ui, glyph::CHEVRON_LEFT, back, "Back"),
            nav_button(ui, glyph::CHEVRON_RIGHT, forward, "Forward"),
            nav_button(ui, UP, up, "Up"),
            nav_button(ui, RELOAD, Some(Msg::Reload), "Refresh"),
            path_el,
            search,
        ]
        .spacing(4)
        .align_y(Alignment::Center),
    )
    .padding([8, 12])
    .into()
}

fn path_bar<'a>(app: &'a PickerApp, ui: Ui, room: f32) -> Element<'a, Msg> {
    if let Some(typed) = &app.path_edit {
        return ui
            .text_field("Folder path", typed)
            .id(PATH_ID)
            .on_input(Msg::PathTyped)
            .on_submit(Msg::PathSubmit)
            .padding([6, 12])
            .size(13)
            .width(Length::Fill)
            .into();
    }
    let crumbs = app.model.crumbs(&app.home);
    if crumbs.is_empty() {
        let title = app.model.location.title(&app.home);
        return mouse_area(
            ui.well(
                container(text(title).size(13).color(ui.ink()))
                    .center_y(Length::Fill)
                    .padding([0, 12]),
                8.0,
            )
            .width(Length::Fill)
            .height(32),
        )
        .on_press(Msg::EditPath)
        .into();
    }
    crumb_row(ui, crumbs, room)
}

/// As many of the last folders as fit, each one a button.
fn crumb_row<'a>(ui: Ui, crumbs: Vec<Crumb>, room: f32) -> Element<'a, Msg> {
    let mut used = 0.0;
    let mut from = crumbs.len();
    for (i, c) in crumbs.iter().enumerate().rev() {
        let w = draw::measure(&c.label, 13.0, 4000.0).width + 28.0;
        if used + w > room && i + 1 < crumbs.len() {
            break;
        }
        used += w;
        from = i;
    }
    let mut line = row![].spacing(4).align_y(Alignment::Center);
    if from > 0 {
        line = line.push(text("\u{2026}").size(13).color(ui.mute()));
    }
    let last = crumbs.len() - 1;
    for (i, crumb) in crumbs.into_iter().enumerate().skip(from) {
        if i > from {
            line = line.push(glyph::line(glyph::CHEVRON_RIGHT, 12.0, ui.mute()));
        }
        let label = draw::fitted(&crumb.label, 13.0, (room - 24.0).max(40.0), 1);
        let color = if i == last { ui.ink() } else { ui.mute() };
        line = line.push(
            ui.tile_button(
                container(text(label).size(13).color(color))
                    .center_y(Length::Fill)
                    .padding([0, 8]),
                Some(Msg::Crumb(crumb.path)),
                false,
                false,
            )
            .height(24),
        );
    }
    let well = ui
        .well(line, 8.0)
        .padding([4, 8])
        .width(Length::Fill)
        .height(32)
        .clip(true);
    mouse_area(well).on_press(Msg::EditPath).into()
}

fn content_area<'a>(app: &'a PickerApp, cx: &'a Cx<Msg>) -> Element<'a, Msg> {
    let ui = cx.ui;
    let m = &app.model;
    if m.len() == 0 {
        return empty_state(app, ui);
    }
    FileView {
        ui,
        model: m,
        view_mode: app.prefs.view,
        scroll: app.scroll,
        thumbs: &app.thumbs,
        types: app.request.filters.is_empty(),
        list_focused: app.control() == Some(Control::List),
        on: Box::new(Msg::View),
    }
    .into()
}

fn empty_state<'a>(app: &'a PickerApp, ui: Ui) -> Element<'a, Msg> {
    let m = &app.model;
    if m.loading {
        return container(text("Reading folder\u{2026}").size(13).color(ui.mute()))
            .center(Length::Fill)
            .into();
    }
    let (message, action): (String, Option<(&'static str, Msg)>) = if let Some(err) = &m.error {
        (err.to_string(), Some(("Go to Home", Msg::GoHome)))
    } else if matches!(m.location, Location::Search { .. }) {
        (
            "Nothing matches your search.".into(),
            Some(("Clear search", Msg::SearchClear)),
        )
    } else if matches!(m.location, Location::Recent) {
        (
            "No recent files yet.".into(),
            Some(("Go to Home", Msg::GoHome)),
        )
    } else if !m.all.is_empty() && app.active_filter.is_some() {
        (
            "No files match this filter.".into(),
            Some(("Show all files", Msg::ShowAllFiles)),
        )
    } else {
        let new = app
            .makes_folders()
            .then_some(("New folder", Msg::OpenNewFolder));
        ("This folder is empty.".into(), new)
    };
    let mut col = column![text(message).size(13).color(ui.mute())]
        .spacing(12)
        .align_x(Alignment::Center);
    if let Some((btn_label, msg)) = action {
        col = col.push(ui.button(btn_label, Kind::Plain, Some(msg), false));
    }
    container(col).center(Length::Fill).padding(16).into()
}

fn bottom_bar<'a>(app: &'a PickerApp, cx: &'a Cx<Msg>) -> Element<'a, Msg> {
    let ui = cx.ui;
    let mut col = column![].spacing(8);
    if matches!(app.request.mode, PickerMode::SaveFile { .. }) {
        let name_input = ui
            .text_field("File name", &app.save_name)
            .id(SAVE_NAME_ID)
            .on_input(Msg::SaveNameTyped)
            .size(13)
            .width(Length::Fill);
        col = col.push(
            row![
                text("Name").size(13).color(ui.mute()).width(LABEL),
                name_input
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        );
        if !app.request.filters.is_empty() {
            col = col.push(type_row(app, ui, "Save as type"));
        }
    } else if let PickerMode::SaveFiles { files } = &app.request.mode {
        let summary = match files.len() {
            0 => "Choose a folder to save into.".to_owned(),
            1 => format!(
                "Saving {} into this folder.",
                nexus_portal::picker::shown_bytes(&files[0])
            ),
            n => format!("Saving {n} files into this folder."),
        };
        col = col.push(text(summary).size(12).color(ui.mute()));
    }
    let saving = matches!(app.request.mode, PickerMode::SaveFile { .. });
    let typed = !saving && !app.request.filters.is_empty();
    let has_extras = typed || !app.choices.is_empty();
    let narrow = cx.size.width < 720.0;
    if has_extras && narrow {
        col = col.push(extras_row(app, ui, typed));
        col = col.push(actions_row(app, ui, false, typed));
    } else {
        col = col.push(actions_row(app, ui, has_extras, typed));
    }
    container(col).padding([8, 12]).width(Length::Fill).into()
}

/// The file type menu with its label, on the same edge as the name field.
fn type_row<'a>(app: &'a PickerApp, ui: Ui, caption: &'static str) -> Element<'a, Msg> {
    let chosen = app.active_filter.and_then(|i| app.request.filters.get(i));
    let label = chosen.map_or_else(|| "All files".into(), kinds::label);
    let content = row![
        text(draw::fitted(&label, 13.0, 260.0, 1))
            .size(13)
            .color(ui.ink()),
        glyph::line(glyph::CHEVRON_DOWN, 12.0, ui.mute()),
    ]
    .spacing(8)
    .align_y(Alignment::Center);
    let menu = ui
        .tile_button(
            container(content).center_y(Length::Fill).padding([0, 12]),
            Some(Msg::PickFilterMenu),
            false,
            app.control() == Some(Control::Filter),
        )
        .height(36);
    row![
        text(caption).size(13).color(ui.mute()).width(LABEL),
        ui.well(menu, 8.0),
    ]
    .spacing(8)
    .align_y(Alignment::Center)
    .into()
}

fn extras_row<'a>(app: &'a PickerApp, ui: Ui, typed: bool) -> Element<'a, Msg> {
    let mut bar = row![].spacing(8).align_y(Alignment::Center);
    if typed {
        bar = bar.push(type_row(app, ui, "File type"));
    }
    for (i, choice) in app.choices.iter().enumerate() {
        let focused = app.control() == Some(Control::Choice(i));
        bar = bar.push(choice_control(ui, i, choice, focused));
    }
    bar.into()
}

fn choice_control<'a>(ui: Ui, idx: usize, choice: &Choice, focused: bool) -> Element<'a, Msg> {
    let label = draw::fitted(&choice.label, 13.0, 140.0, 1);
    if choice.options.is_empty() {
        let on = choice.selected == "true";
        return row![
            ui.toggle(on, Some(Msg::ToggleChoice(idx)), focused),
            text(label).size(13).color(ui.ink()),
        ]
        .spacing(8)
        .align_y(Alignment::Center)
        .into();
    }
    let current = choice
        .options
        .iter()
        .find(|(id, _)| *id == choice.selected)
        .map_or("", |(_, l)| l.as_str());
    let text_lbl = draw::fitted(&format!("{label}: {current}"), 13.0, 180.0, 1);
    let inner = row![
        text(text_lbl).size(13).color(ui.ink()),
        glyph::line(glyph::CHEVRON_DOWN, 12.0, ui.mute()),
    ]
    .spacing(8)
    .align_y(Alignment::Center);
    ui.well(
        ui.tile_button(
            container(inner).center_y(Length::Fill).padding([0, 12]),
            Some(Msg::PickChoiceMenu(idx)),
            false,
            focused,
        )
        .height(36),
        8.0,
    )
    .into()
}

fn actions_row<'a>(
    app: &'a PickerApp,
    ui: Ui,
    include_extras: bool,
    typed: bool,
) -> Element<'a, Msg> {
    let mut bar = row![].spacing(8).align_y(Alignment::Center);
    if include_extras {
        bar = bar.push(extras_row(app, ui, typed));
    }
    let accept_msg = app.can_accept().then_some(Msg::Confirm);
    bar = bar
        .push(Space::new().width(Length::Fill))
        .push(ui.button(
            "Cancel",
            Kind::Plain,
            Some(Msg::Cancel),
            app.control() == Some(Control::Cancel),
        ))
        .push(ui.button(
            app.request.accept_label.as_str(),
            if app.can_accept() {
                Kind::Solid
            } else {
                Kind::Plain
            },
            accept_msg,
            app.control() == Some(Control::Accept),
        ));
    bar.into()
}

pub fn new_folder_modal<'a>(ui: Ui, name: &str, err: Option<&str>) -> (Element<'a, Msg>, Msg) {
    let mut col = column![
        text("New folder")
            .size(15)
            .font(nexus_ui::bold())
            .color(ui.ink()),
        ui.text_field("Folder name", name)
            .id(NEW_FOLDER_ID)
            .on_input(Msg::NewFolderTyped)
            .on_submit(Msg::CreateFolder)
            .size(13)
            .width(Length::Fill),
    ]
    .spacing(12);
    if let Some(err) = err {
        col = col.push(text(err.to_owned()).size(12).color(ui.states().low));
    }
    let create_msg = (!name.trim().is_empty()).then_some(Msg::CreateFolder);
    col = col.push(
        row![
            Space::new().width(Length::Fill),
            ui.button("Cancel", Kind::Plain, Some(Msg::CancelModal), false),
            ui.button("Create", Kind::Solid, create_msg, false),
        ]
        .spacing(8),
    );
    let card = ui.panel(col.padding(16), 12.0).width(360);
    (card.into(), Msg::CancelModal)
}
