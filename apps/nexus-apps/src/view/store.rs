//! Debian AppStream store page.

use crate::app::{Apps, Msg};
use crate::view::{empty_state, row_card, same, two_lines};
use iced::{
    Alignment, Element, Length,
    widget::{column, container, row, text},
};
use nexus_app::Cx;
use nexus_apps::store::{Entry, GROUPS};
use nexus_ui::{Kind, Ui, bold, icons::Picture};
use shell_core::icons::IconId;

pub fn view<'a>(
    app: &'a Apps,
    cx: &'a Cx<Msg>,
    page: iced::widget::Column<'a, Msg>,
) -> iced::widget::Column<'a, Msg> {
    let ui = cx.ui;
    let wide = cx.size.width >= 640.0;
    let page = page
        .push(app.search_bar(ui, "Search Debian's apps"))
        .push(groups_bar(app, ui));
    match &app.store {
        None => return page.push(empty_state(ui, "Reading the list of apps", None, None)),
        Some(s) if s.is_empty() => {
            return page.push(empty_state(
                ui,
                "The list of apps is not here yet.",
                Some("Check for updates while online to download Debian's app catalog."),
                Some(("Check for updates", Kind::Solid, Msg::CheckUpdates)),
            ));
        }
        Some(_) => {}
    }
    let found = app.found();
    if found.is_empty() {
        return page.push(empty_state(
            ui,
            "No app matches your search.",
            None,
            Some(("Show all", Kind::Plain, Msg::Group(0))),
        ));
    }
    let mut list = column![].spacing(4);
    for (at, e) in found.iter().take(app.shown).enumerate() {
        list = list.push(store_row(app, ui, at, e, wide));
    }
    if found.len() > app.shown {
        list = list.push(
            container(ui.button("Show more", Kind::Plain, Some(Msg::More), false)).padding([8, 0]),
        );
    }
    page.push(ui.scroll(list).height(Length::Fill))
}

fn groups_bar<'a>(app: &'a Apps, ui: Ui) -> Element<'a, Msg> {
    let focused_msg = app.ring.and_then(|i| app.controls().into_iter().nth(i));
    let mut groups = row![].spacing(4);
    for (i, (label, _)) in GROUPS.iter().enumerate() {
        let on = i == app.group;
        let msg = Msg::Group(i);
        let focused = focused_msg.as_ref().is_some_and(|m| same(m, &msg));
        let txt = if on {
            text(*label).size(12).font(bold()).color(ui.ink())
        } else {
            text(*label).size(12).color(ui.mute())
        };
        let chip = ui
            .tile_button(
                container(txt).center_y(Length::Fill).padding([0, 12]),
                Some(msg),
                false,
                focused,
            )
            .height(32);
        let item: Element<'a, Msg> = if on {
            ui.well(chip, 8.0).into()
        } else {
            chip.into()
        };
        groups = groups.push(item);
    }
    groups.wrap().into()
}

fn store_row<'a>(app: &'a Apps, ui: Ui, at: usize, e: &'a Entry, wide: bool) -> Element<'a, Msg> {
    let icon: Element<'a, Msg> = match app.store_icons.get(&e.package) {
        Some(pic) => pic.view(32.0, 1.0),
        None => Picture::of(IconId::Apps).view(32.0, 1.0),
    };
    let max_name = if wide { 48 } else { 26 };
    let left = row![icon, two_lines(ui, &e.name, &e.summary, max_name)]
        .spacing(12)
        .align_y(Alignment::Center)
        .into();
    let action = match (app.job_on(&e.package), app.installed_package(&e.package)) {
        (Some(j), _) => ui.button("Show", Kind::Plain, Some(Msg::Show(j.id)), false),
        (None, Some(i)) => ui.button("Open", Kind::Plain, Some(Msg::Open(i)), false),
        (None, None) => ui.button(
            "Install",
            Kind::Plain,
            Some(Msg::Install(e.package.clone())),
            false,
        ),
    };
    let selected = at == app.selected;
    let focused = selected && app.ring.is_none();
    row_card(ui, at, selected, focused, left, action.into())
}
