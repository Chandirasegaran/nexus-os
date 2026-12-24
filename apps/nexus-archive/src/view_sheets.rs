//! Modal sheets: password, new folder, rename, zip comment, save profile, and help.

use crate::actions::field_id;
use crate::app::{Archives, Msg, Sheet};
use iced::Element;
use iced::Length;
use iced::widget::{Space, column, row};
use nexus_app::{Cx, Kind, Ui};

pub fn sheet_view<'a>(app: &'a Archives, cx: &'a Cx<Msg>) -> Option<Element<'a, Msg>> {
    let ui = cx.ui;
    let sheet = app.sheet.as_ref()?;
    if matches!(sheet, Sheet::Help) {
        return Some(help_sheet(ui));
    }
    let (title, body, ok): (&str, Element<'a, Msg>, &str) = match sheet {
        Sheet::Password { value, wrong, .. } => {
            let field = ui
                .text_field("Password", value)
                .id(field_id())
                .secure(true)
                .on_input(Msg::SheetField)
                .on_submit(Msg::AcceptSheet);
            let why = if *wrong {
                "That password is not right."
            } else {
                "This archive is protected."
            };
            (
                "Password",
                column![ui.muted(why).size(13), field].spacing(12).into(),
                "Open",
            )
        }
        Sheet::NewFolder { value } => {
            let field = ui
                .text_field("Folder name", value)
                .id(field_id())
                .on_input(Msg::SheetField)
                .on_submit(Msg::AcceptSheet);
            ("New folder", field.into(), "Create")
        }
        Sheet::Rename { value, .. } => {
            let field = ui
                .text_field("New name", value)
                .id(field_id())
                .on_input(Msg::SheetField)
                .on_submit(Msg::AcceptSheet);
            ("Rename entry", field.into(), "Rename")
        }
        Sheet::Comment { value } => {
            let field = ui
                .text_field("Zip comment", value)
                .id(field_id())
                .on_input(Msg::SheetField)
                .on_submit(Msg::AcceptSheet);
            ("Archive comment", field.into(), "Save")
        }
        Sheet::SaveProfile { value } => {
            let field = ui
                .text_field("Profile name", value)
                .id(field_id())
                .on_input(Msg::SheetField)
                .on_submit(Msg::AcceptSheet);
            ("Save profile", field.into(), "Save")
        }
        Sheet::Help => unreachable!(),
    };
    let buttons = row![
        Space::new().width(Length::Fill),
        ui.button("Cancel", Kind::Plain, Some(Msg::DismissSheet), false),
        ui.button(ok, Kind::Solid, Some(Msg::AcceptSheet), false),
    ]
    .spacing(8);
    let card = column![ui.heading(title), body, buttons].spacing(16);
    Some(ui.panel(card.padding(24), 16.0).width(380).into())
}

fn help_sheet<'a>(ui: Ui) -> Element<'a, Msg> {
    let lines = column![
        ui.heading("Archives help"),
        ui.text("Open: zip, 7z, rar, tar (.gz, .xz, .zst, .bz2), iso, deb, rpm, cab, lzh, arj.")
            .size(13),
        ui.text("Create & convert: zip, 7z, tar.gz, tar.xz, tar.zst (including split volumes).")
            .size(13),
        ui.muted(
            "Making .rar archives is not possible because only RAR's own program may write them."
        )
        .size(13),
        ui.muted("RAR files locked with a password are not opened.")
            .size(13),
        ui.rule(),
        ui.heading("Keyboard shortcuts"),
        shortcut_row("Ctrl+O", "Open archive", ui),
        shortcut_row("Ctrl+F", "Search inside archive", ui),
        shortcut_row("Ctrl+E", "Unpack selected or all", ui),
        shortcut_row("Ctrl+A", "Select all in folder", ui),
        shortcut_row("Ctrl+1..4", "Switch Browse, Create, Tools, Queue", ui),
        shortcut_row("Space / Enter", "Select / open folder or file", ui),
        shortcut_row("F2 / Del", "Rename / delete inside writable archive", ui),
        row![
            Space::new().width(Length::Fill),
            ui.button("Close", Kind::Solid, Some(Msg::DismissSheet), false),
        ],
    ]
    .spacing(8);
    ui.panel(lines.padding(24), 16.0).width(460).into()
}

fn shortcut_row<'a>(keys: &'a str, what: &'a str, ui: Ui) -> Element<'a, Msg> {
    row![
        ui.text(keys).font(nexus_ui::mono()).size(12).width(120),
        ui.muted(what).size(13),
    ]
    .spacing(8)
    .into()
}
