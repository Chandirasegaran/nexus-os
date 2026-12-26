//! Installed apps page.

use crate::app::{Apps, Msg};
use crate::view::{empty_state, row_card, size_cell, two_lines};
use iced::{
    Alignment, Element, Length,
    widget::{column, row},
};
use nexus_app::Cx;
use nexus_apps::model::{self, Row, Source};
use nexus_ui::{Kind, Ui};

pub fn view<'a>(
    app: &'a Apps,
    cx: &'a Cx<Msg>,
    page: iced::widget::Column<'a, Msg>,
) -> iced::widget::Column<'a, Msg> {
    let ui = cx.ui;
    let sort_ring = app
        .ring
        .and_then(|i| app.controls().into_iter().nth(i))
        .and_then(|m| match m {
            Msg::BySize(b) => Some(usize::from(b)),
            _ => None,
        });
    let sort = ui.segmented(
        &["Name", "Size"],
        usize::from(app.by_size),
        |i| Msg::BySize(i == 1),
        sort_ring,
    );
    let page = page.push(
        row![app.search_bar(ui, "Search your apps"), sort]
            .spacing(8)
            .align_y(Alignment::Center),
    );
    let Some(rows) = &app.rows else {
        return page.push(empty_state(ui, "Looking for apps", None, None));
    };
    let visible = app.visible();
    if visible.is_empty() {
        return if app.query.is_empty() {
            page.push(empty_state(
                ui,
                "No apps installed yet.",
                None,
                Some(("Open Store", Kind::Solid, Msg::Page(2))),
            ))
        } else {
            page.push(empty_state(
                ui,
                "No app matches your search.",
                None,
                Some(("Clear search", Kind::Plain, Msg::Cancel)),
            ))
        };
    }
    let wide = cx.size.width >= 640.0;
    let roomy = cx.size.width >= 720.0;
    let mut list = column![].spacing(4);
    for (at, &i) in visible.iter().enumerate() {
        list = list.push(app_row(app, ui, at, i, &rows[i], wide, roomy));
    }
    page.push(ui.scroll(list).height(Length::Fill))
}

fn app_row<'a>(
    app: &'a Apps,
    ui: Ui,
    at: usize,
    i: usize,
    row_data: &'a Row,
    wide: bool,
    roomy: bool,
) -> Element<'a, Msg> {
    let source = match &row_data.source {
        Source::Deb { local: false, .. } => "Debian package",
        Source::Deb { local: true, .. } => "Does not update by itself",
        Source::User { appimage: true, .. } => "AppImage",
        Source::User { .. } => "Archive",
    };
    let mut detail = vec![row_data.version.clone(), source.to_owned()];
    // The date is the first to go when the line gets tight.
    if roomy {
        detail.push(model::date(row_data.installed));
    }
    detail.retain(|d| !d.is_empty());
    let job = match &row_data.source {
        Source::Deb { package, .. } => app.job_on(package),
        Source::User { .. } => None,
    };
    let detail = match job {
        Some(j) => j.line(),
        None => detail.join(" · "),
    };
    let icon = app
        .app_icons
        .get(&row_data.id)
        .cloned()
        .unwrap_or_else(|| nexus_ui::icons::tile(&row_data.name));
    let max_name = if wide { 44 } else { 24 };
    let left = row![
        icon.view(32.0, 1.0),
        two_lines(ui, &row_data.name, &detail, max_name)
    ]
    .spacing(12)
    .align_y(Alignment::Center)
    .into();
    let mut right = row![].spacing(8).align_y(Alignment::Center);
    if wide {
        right = right.push(size_cell(ui, row_data.kb));
    }
    right = match job {
        Some(j) => right.push(ui.button("Show", Kind::Plain, Some(Msg::Show(j.id)), false)),
        None => {
            right = right.push(ui.button("Open", Kind::Plain, Some(Msg::Open(i)), false));
            // Only what was installed here can be changed.
            if matches!(row_data.source, Source::User { .. }) {
                right = right.push(ui.button("Edit", Kind::Plain, Some(Msg::Edit(i)), false));
            }
            right.push(ui.button("Uninstall", Kind::Plain, Some(Msg::Uninstall(i)), false))
        }
    };
    let selected = at == app.selected;
    let focused = selected && app.ring.is_none();
    row_card(ui, at, selected, focused, left, right.into())
}
