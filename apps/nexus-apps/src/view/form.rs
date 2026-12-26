//! The sheet of an archive or AppImage: filled in by what was read from it,
//! changeable, confirmed once.

use crate::app::{Apps, Msg};
use crate::form::{self, Form, FormMsg, Stop};
use crate::view::{body_text, muted_line};
use iced::{
    Alignment, Element, Length,
    widget::{Space, column, container, row},
};
use nexus_app::Cx;
use nexus_apps::{model, user::CATEGORIES};
use nexus_ui::{Kind, Ui};

const LABEL: f32 = 112.0;

pub fn sheet<'a>(app: &'a Apps, cx: &'a Cx<Msg>, form: &'a Form) -> Element<'a, Msg> {
    let ui = cx.ui;
    let at = form::stop_at(form, app.ring);
    let mut content = column![icons(ui, form, at)].spacing(12);
    content = content
        .push(field(
            ui,
            "Name",
            form::NAME,
            "",
            &form.choices.name,
            FormMsg::Name,
            form.wrong.name,
        ))
        .push(field(
            ui,
            "Version",
            form::VERSION,
            "Not known",
            &form.choices.version,
            FormMsg::Version,
            None,
        ));
    content = content.push(programs(ui, form, at));
    content = content.push(categories(ui, form, at)).push(field(
        ui,
        "Terminal command",
        form::COMMAND,
        "None",
        &form.choices.command,
        FormMsg::Command,
        form.wrong.command,
    ));
    for line in facts(form) {
        content = content.push(muted_line(ui, line));
    }

    let ok = (!form.wrong.any()).then_some(Msg::Confirm);
    let actions = row![
        Space::new().width(Length::Fill),
        ui.button("Cancel", Kind::Plain, Some(Msg::Cancel), at == Some(Stop::Cancel)),
        ui.button(form.verb(), Kind::Solid, ok, at == Some(Stop::Confirm)),
    ]
    .spacing(8);
    // The buttons stay in sight; the rest scrolls when the screen is low.
    let room = (cx.size.height - 176.0).max(120.0);
    let scrolled = container(
        ui.scroll(container(content).padding(iced::Padding::ZERO.right(10)))
            .id(form::SCROLL),
    )
    .max_height(room);
    ui.panel(column![scrolled, actions].spacing(12).padding(24), 16.0)
        .max_width(560)
        .into()
}

fn icons<'a>(ui: Ui, form: &'a Form, at: Option<Stop>) -> Element<'a, Msg> {
    let chosen = form.pictures.get(form.choices.icon);
    let large = match chosen {
        Some(p) => p.view(96.0, 1.0),
        None => nexus_ui::icons::tile(&form.choices.name).view(96.0, 1.0),
    };
    let mut col = column![large].spacing(8).align_x(Alignment::Center);
    if chosen.is_none() {
        col = col.push(muted_line(ui, "No picture found in the package"));
    }
    if form.pictures.len() > 1 {
        let mut all = row![].spacing(4);
        for (i, p) in form.pictures.iter().enumerate() {
            let on = i == form.choices.icon;
            let tile = container(p.view(32.0, 1.0)).padding(6);
            all = all.push(
                ui.tile_button(
                    tile,
                    Some(Msg::Form(FormMsg::Icon(i))),
                    on,
                    on && at == Some(Stop::Icons),
                )
                .padding(0),
            );
        }
        col = col.push(all.wrap());
    }
    let choose = (!form.choosing).then_some(Msg::Form(FormMsg::ChoosePicture));
    col = col.push(ui.button(
        "Choose a picture",
        Kind::Plain,
        choose,
        at == Some(Stop::ChoosePicture),
    ));
    container(col).center_x(Length::Fill).into()
}

fn labelled<'a>(ui: Ui, label: &'a str, what: Element<'a, Msg>) -> Element<'a, Msg> {
    row![container(body_text(ui, label)).width(LABEL), what]
        .spacing(8)
        .align_y(Alignment::Center)
        .into()
}

fn field<'a>(
    ui: Ui,
    label: &'a str,
    id: &'static str,
    hint: &str,
    value: &str,
    change: fn(String) -> FormMsg,
    wrong: Option<&'static str>,
) -> Element<'a, Msg> {
    let input = ui
        .text_field(hint, value)
        .id(id)
        .on_input(move |v| Msg::Form(change(v)))
        .on_submit(Msg::Confirm);
    let mut line = row![input].spacing(8).align_y(Alignment::Center);
    if let Some(why) = wrong {
        line = line.push(container(ui.text(why).size(12)).width(150));
    }
    labelled(ui, label, line.into())
}

fn programs<'a>(ui: Ui, form: &'a Form, at: Option<Stop>) -> Element<'a, Msg> {
    let all = &form.staged.programs;
    if let [only] = all.as_slice() {
        return labelled(ui, "Program", muted_line(ui, only.display().to_string()));
    }
    let mut col = column![].spacing(4);
    for (i, p) in all.iter().enumerate() {
        let on = i == form.choices.program;
        let kind = if on { Kind::Solid } else { Kind::Plain };
        col = col.push(ui.button(
            p.display().to_string(),
            kind,
            Some(Msg::Form(FormMsg::Program(i))),
            on && at == Some(Stop::Program),
        ));
    }
    labelled(ui, "Program", col.into())
}

fn categories<'a>(ui: Ui, form: &'a Form, at: Option<Stop>) -> Element<'a, Msg> {
    let mut all = row![].spacing(4);
    for (label, group) in CATEGORIES {
        let on = form.choices.category == group;
        let kind = if on { Kind::Solid } else { Kind::Plain };
        all = all.push(ui.button(
            label,
            kind,
            Some(Msg::Form(FormMsg::Category(group))),
            on && at == Some(Stop::Category),
        ));
    }
    labelled(ui, "Category", all.wrap().vertical_spacing(4).into())
}

fn facts(form: &Form) -> Vec<String> {
    let r = &form.staged.record;
    let mut facts = Vec::new();
    if r.kb > 0 {
        facts.push(format!("Size {}", model::size(r.kb)));
    }
    let kind = if r.appimage { "AppImage" } else { "Archive" };
    facts.push(format!("{kind}, for you only, no password needed"));
    if let Some(old) = &form.staged.replaces {
        facts.push(if old.is_empty() {
            "Replaces the one installed. Settings stay.".to_owned()
        } else {
            format!("Replaces version {old}. Settings stay.")
        });
    }
    facts
}
