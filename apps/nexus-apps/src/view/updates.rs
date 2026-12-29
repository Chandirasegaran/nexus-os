//! System and app updates page.

use crate::app::{Apps, Msg};
use crate::view::{empty_state, heading, muted_line, row_card, size_cell, two_lines};
use iced::{
    Alignment, Element, Length,
    widget::{Space, column, row},
};
use nexus_app::Cx;
use nexus_appd::Change;
use nexus_apps::{
    jobs::What,
    model::{self, Updates},
};
use nexus_ui::{Kind, Ui};

pub fn view<'a>(
    app: &'a Apps,
    cx: &'a Cx<Msg>,
    mut page: iced::widget::Column<'a, Msg>,
) -> iced::widget::Column<'a, Msg> {
    let ui = cx.ui;
    let wide = cx.size.width >= 640.0;
    match &app.updates {
        None => {
            page = page.push(empty_state(ui, "Looking for updates", None, None));
        }
        Some(Err(e)) => {
            page = page.push(empty_state(
                ui,
                e.as_str(),
                None,
                Some(("Check again", Kind::Solid, Msg::CheckUpdates)),
            ));
        }
        Some(Ok(u)) if u.update.install.is_empty() => {
            page = page.push(empty_state(
                ui,
                "Everything is up to date.",
                Some("Settings, Update says what installs by itself. Nothing restarts by itself."),
                Some(("Check again", Kind::Solid, Msg::CheckUpdates)),
            ));
        }
        Some(Ok(u)) => {
            page = updates_list(app, ui, u, wide, page);
        }
    }
    extras_footer(app, ui, page)
}

fn updates_list<'a>(
    app: &'a Apps,
    ui: Ui,
    u: &'a Updates,
    wide: bool,
    page: iced::widget::Column<'a, Msg>,
) -> iced::widget::Column<'a, Msg> {
    let summary = format!(
        "{} to update, {}",
        u.update.install.len(),
        model::size(u.update.install.iter().map(|c| c.kb).sum())
    );
    let head = row![
        heading(ui, summary),
        Space::new().width(Length::Fill),
        app.control_button(ui, "Check again", Kind::Plain, Msg::CheckUpdates),
        app.control_button(
            ui,
            "Update all",
            Kind::Solid,
            Msg::Run(What::Update(Vec::new()), "updates".into()),
        ),
    ]
    .spacing(8)
    .align_y(Alignment::Center);
    let mut list = column![].spacing(4);
    for (at, c) in u.update.install.iter().enumerate() {
        list = list.push(update_row(app, ui, at, c, wide));
    }
    page.push(head)
        .push(muted_line(
            ui,
            "Settings, Update says what installs by itself. Nothing restarts by itself.",
        ))
        .push(ui.scroll(list).height(Length::Fill))
}

fn update_row<'a>(app: &'a Apps, ui: Ui, at: usize, c: &'a Change, wide: bool) -> Element<'a, Msg> {
    let detail = match &c.old {
        Some(old) => format!("{old} \u{2192} {}", c.new.as_deref().unwrap_or_default()),
        None => format!("new, {}", c.new.as_deref().unwrap_or_default()),
    };
    let job = app.job_on(&c.name);
    let detail = job.map_or(detail, |j| j.line());
    let max_name = if wide { 48 } else { 26 };
    let left = two_lines(ui, &c.name, &detail, max_name);
    let mut right = row![size_cell(ui, c.kb)]
        .spacing(8)
        .align_y(Alignment::Center);
    if let Some(j) = job {
        right = right.push(ui.button("Show", Kind::Plain, Some(Msg::Show(j.id)), false));
    } else if c.old.is_some() {
        let msg = Msg::Run(What::Update(vec![c.name.clone()]), c.name.clone());
        right = right.push(ui.button("Update", Kind::Plain, Some(msg), false));
    }
    let selected = at == app.selected;
    let focused = selected && app.ring.is_none();
    row_card(ui, at, selected, focused, left, right.into())
}

fn extras_footer<'a>(
    app: &'a Apps,
    ui: Ui,
    mut page: iced::widget::Column<'a, Msg>,
) -> iced::widget::Column<'a, Msg> {
    if let Some(Ok(u)) = &app.updates
        && !u.unused.remove.is_empty()
    {
        let cleanup = row![
            two_lines(
                ui,
                "Packages nothing needs",
                &model::names(&u.unused.remove),
                44
            ),
            app.control_button(
                ui,
                "Clean up",
                Kind::Plain,
                Msg::Run(What::CleanUp, "cleaning up".into()),
            ),
        ]
        .spacing(12)
        .align_y(Alignment::Center);
        page = page.push(ui.well(cleanup.padding([8, 12]), 8.0).width(Length::Fill));
    }
    if let Some(u) = app.status.undo.first() {
        let undo = row![
            two_lines(
                ui,
                &format!("Last update: {}", model::date(u.when)),
                &u.packages.join(", "),
                44
            ),
            app.control_button(ui, "Undo", Kind::Plain, Msg::AskUndo),
        ]
        .spacing(12)
        .align_y(Alignment::Center);
        page = page.push(ui.well(undo.padding([8, 12]), 8.0).width(Length::Fill));
    }
    page
}
