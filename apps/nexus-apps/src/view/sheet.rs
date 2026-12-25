//! Modal sheet for an opened `.deb`, AppImage, archive, or unsupported file.

use crate::app::{Apps, Msg, Sheet};
use crate::view::{bar, body_text, muted_line};
use iced::{
    Element, Length,
    widget::{Space, column, container, row, text},
};
use nexus_app::Cx;
use nexus_appd::DebInfo;
use nexus_apps::{
    jobs::{self, Item, State},
    model,
    user::Staged,
};
use nexus_ui::{Kind, Ui, bold};

pub fn sheet_modal<'a>(app: &'a Apps, cx: &'a Cx<Msg>, sheet: &'a Sheet) -> Element<'a, Msg> {
    let ui = cx.ui;
    let mut content = column![].spacing(12).max_width(500);
    let mut actions = row![Space::new().width(Length::Fill)].spacing(8);
    let cancel = |label| app.control_button(ui, label, Kind::Plain, Msg::Cancel);
    match sheet {
        Sheet::Reading(name) => {
            content = content
                .push(title(ui, name))
                .push(muted_line(ui, "Looking inside"));
            actions = actions.push(cancel("Cancel"));
        }
        Sheet::Placing(name) => {
            content = content
                .push(title(ui, name))
                .push(muted_line(ui, "Installing"))
                .push(bar(cx, None, app.phase));
        }
        &Sheet::Job(id) => {
            if let Some(job) = app.job(id) {
                content = job_body(app, cx, content, job);
                actions = actions.push(cancel("Close"));
                let button = match &job.state {
                    _ if job.cancellable() => Some(("Cancel", Kind::Plain, Msg::Stop(id))),
                    State::Done if app.installed_by(job).is_some() => {
                        Some(("Open", Kind::Solid, Msg::OpenDone(id)))
                    }
                    State::Failed(_) => Some(("Details", Kind::Plain, Msg::Details)),
                    State::NoRoom => Some(("Continue anyway", Kind::Solid, Msg::Retry(id))),
                    _ => None,
                };
                if let Some((label, kind, msg)) = button {
                    actions = actions.push(app.control_button(ui, label, kind, msg));
                }
            }
        }
        Sheet::Deb(info, verb, _) => {
            content = deb_body(ui, content, info);
            actions = actions.push(cancel("Cancel"));
            match &info.plan.refused {
                Some(why) => content = content.push(body_text(ui, why.as_str())),
                None => {
                    actions = actions.push(app.control_button(ui, verb, Kind::Solid, Msg::Confirm));
                }
            }
        }
        Sheet::User(staged, chosen) => {
            content = user_body(app, ui, content, staged, *chosen);
            let verb = if staged.replaces.is_some() {
                "Replace"
            } else {
                "Install"
            };
            actions = actions.push(cancel("Cancel")).push(app.control_button(
                ui,
                verb,
                Kind::Solid,
                Msg::Confirm,
            ));
        }
        Sheet::Text(heading_text, words, find) => {
            content = content
                .push(title(ui, heading_text))
                .push(body_text(ui, words.as_str()));
            actions = actions.push(cancel("Close"));
            if let Some(name) = find {
                actions = actions.push(app.control_button(
                    ui,
                    "Look in the Store",
                    Kind::Solid,
                    Msg::Find(name.clone()),
                ));
            }
        }
    }
    content = content.push(actions);
    ui.panel(ui.scroll(container(content).padding(24)), 16.0)
        .max_width(520)
        .max_height((cx.size.height - 80.0).max(200.0))
        .into()
}

fn job_body<'a>(
    app: &'a Apps,
    cx: &'a Cx<Msg>,
    mut col: iced::widget::Column<'a, Msg>,
    job: &'a Item,
) -> iced::widget::Column<'a, Msg> {
    let ui = cx.ui;
    match &job.state {
        State::Done => col = col.push(title(ui, &job.outcome())),
        State::Failed(error) => {
            col = col
                .push(title(ui, &job.outcome()))
                .push(body_text(ui, jobs::plainly(error)));
            if app.details {
                col = col.push(muted_line(ui, error.as_str()));
            }
        }
        State::NoRoom => {
            col = col.push(title(ui, "No room for an undo")).push(body_text(
                ui,
                "The disk is too full to keep the old versions. Free some space, or go on without a way back.",
            ));
        }
        State::Waiting(_) | State::Starting | State::Working(..) => {
            col = col.push(title(ui, &job.doing()));
            let line = job.line();
            if line != job.doing() {
                col = col.push(muted_line(ui, line));
            }
            col = col.push(bar(cx, job.percent(), app.phase));
        }
    }
    col
}

fn title<'a>(ui: Ui, words: &str) -> Element<'a, Msg> {
    text(words.to_owned())
        .size(20)
        .font(bold())
        .color(ui.ink())
        .into()
}

fn deb_body<'a>(
    ui: Ui,
    mut col: iced::widget::Column<'a, Msg>,
    info: &'a DebInfo,
) -> iced::widget::Column<'a, Msg> {
    col = col.push(title(ui, &info.package));
    if !info.summary.is_empty() {
        col = col.push(body_text(ui, info.summary.as_str()));
    }
    let mut facts = vec![format!("Version {}", info.version)];
    if let Some(old) = &info.installed {
        facts.push(format!("Installed: {old}"));
    }
    if info.kb > 0 {
        facts.push(format!("Size {}", model::size(info.kb)));
    }
    if !info.maintainer.is_empty() {
        facts.push(format!("From {}", info.maintainer));
    }
    for f in facts {
        col = col.push(muted_line(ui, f));
    }
    let others: Vec<_> = info
        .plan
        .install
        .iter()
        .filter(|c| c.name != info.package)
        .cloned()
        .collect();
    if !others.is_empty() {
        col = col.push(muted_line(
            ui,
            format!("Also installs {}", model::names(&others)),
        ));
    }
    if !info.plan.remove.is_empty() {
        col = col.push(muted_line(
            ui,
            format!("Removes {}", model::names(&info.plan.remove)),
        ));
    }
    if !info.known_source {
        col = col.push(muted_line(
            ui,
            "Its source is not known to this computer and it will not update by itself.",
        ));
    }
    col.push(body_text(
        ui,
        "A package gets full control of the computer while it installs.",
    ))
}

fn user_body<'a>(
    app: &'a Apps,
    ui: Ui,
    mut col: iced::widget::Column<'a, Msg>,
    staged: &'a Staged,
    chosen: usize,
) -> iced::widget::Column<'a, Msg> {
    let r = &staged.record;
    col = col.push(title(ui, &r.name));
    let mut facts = Vec::new();
    if !r.version.is_empty() {
        facts.push(format!("Version {}", r.version));
    }
    if r.kb > 0 {
        facts.push(format!("Size {}", model::size(r.kb)));
    }
    facts.push(
        if r.appimage {
            "AppImage, for you only, no password needed"
        } else {
            "Archive, for you only, no password needed"
        }
        .to_owned(),
    );
    if let Some(old) = &staged.replaces {
        facts.push(format!("Replaces version {old}. Settings stay."));
    }
    for f in facts {
        col = col.push(muted_line(ui, f));
    }
    if staged.unsure {
        col = col.push(body_text(ui, "Which program starts it?"));
        for (i, p) in staged.programs.iter().enumerate() {
            let kind = if i == chosen {
                Kind::Solid
            } else {
                Kind::Plain
            };
            let at = app.ring == Some(i);
            col = col.push(ui.button(p.display().to_string(), kind, Some(Msg::Choose(i)), at));
        }
    }
    col
}
