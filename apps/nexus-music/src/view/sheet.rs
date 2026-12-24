//! The small windows over the page: names, a question, and folders.

use super::{BODY, HEAD, SMALL};
use crate::actions::folder_name;
use crate::app::{Msg, MusicApp, Sheet};
use crate::keys::SHEET_INPUT_ID;
use iced::widget::{Column, Id, column, container, row, space, text};
use iced::{Element, Length};
use nexus_app::Kind;
use nexus_ui::Ui;
use std::path::Path;

fn buttons<'a>(ui: Ui, yes: &'a str) -> Element<'a, Msg> {
    row![
        space::horizontal(),
        ui.button("Cancel", Kind::Plain, Some(Msg::CloseSheet), false),
        ui.button(yes, Kind::Solid, Some(Msg::SheetConfirm), false),
    ]
    .spacing(8)
    .into()
}

fn title<'a>(ui: Ui, words: &'a str) -> Element<'a, Msg> {
    text(words).size(HEAD).font(nexus_ui::bold()).color(ui.ink()).into()
}

fn naming<'a>(ui: Ui, head: &'a str, name: &str, yes: &'a str) -> Column<'a, Msg> {
    let field = ui
        .text_field("Name", name)
        .size(BODY)
        .id(Id::new(SHEET_INPUT_ID))
        .on_input(Msg::SheetInput)
        .on_submit(Msg::SheetConfirm);
    column![title(ui, head), field, buttons(ui, yes)]
}

fn folders<'a>(ui: Ui, dir: &Path, inside: &[std::path::PathBuf]) -> Column<'a, Msg> {
    let place = |name: String, to: &Path| {
        let words = super::line(&name, 300.0, BODY, ui.ink());
        let message = Some(Msg::BrowseFolder(to.to_owned()));
        ui.row_button(words, message, false, false).height(32)
    };
    let mut list = column![].spacing(4);
    if let Some(up) = dir.parent() {
        list = list.push(place("Up one folder".into(), up));
    }
    for f in inside {
        list = list.push(place(folder_name(f), f));
    }
    column![
        title(ui, "Add a folder"),
        ui.muted(super::fit(&dir.to_string_lossy(), 330.0, SMALL)).size(SMALL),
        container(ui.scroll(list)).height(Length::Fixed(240.0)),
        buttons(ui, "Add this folder"),
    ]
}

pub fn sheet<'a>(app: &'a MusicApp, ui: Ui) -> Option<Element<'a, Msg>> {
    let card = match app.sheet.as_ref()? {
        Sheet::NewPlaylist { name, .. } => naming(ui, "New playlist", name, "Create"),
        Sheet::RenamePlaylist { name, .. } => naming(ui, "Rename playlist", name, "Rename"),
        Sheet::DeletePlaylist { name, .. } => column![
            title(ui, "Delete this playlist?"),
            ui.muted(format!("“{name}” is removed. The songs stay.")).size(BODY),
            buttons(ui, "Delete playlist"),
        ],
        Sheet::AddFolder { dir, entries } => folders(ui, dir, entries),
    };
    Some(ui.panel(card.spacing(12).padding(16), 16.0).width(380).into())
}
