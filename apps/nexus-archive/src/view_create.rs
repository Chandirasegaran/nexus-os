//! Create page: pack files/folders with format, level, solid, dictionary, threads,
//! passwords, hidden file names, split volumes, PAR2 recovery, filters, comments, and profiles.

use crate::actions::field_id;
use crate::app::{Archives, Msg, Pick};
use crate::view::ellipsize;
use iced::widget::{Space, column, container, row};
use iced::{Alignment, Element, Length};
use nexus_app::{Cx, Kind, Ui};
use nexus_fs::archive::Format;

const FORMAT_LABELS: [&str; 5] = ["zip", "7z", "tar.gz", "tar.xz", "tar.zst"];
const SPLIT_OPTIONS: [(&str, u64); 5] = [
    ("Single", 0),
    ("1 MB", 1),
    ("10 MB", 10),
    ("100 MB", 100),
    ("700 MB", 700),
];
const PAR2_OPTIONS: [(&str, u8); 4] = [("Off", 0), ("5%", 5), ("10%", 10), ("15%", 15)];

pub fn create_page<'a>(app: &'a Archives, cx: &'a Cx<Msg>) -> Element<'a, Msg> {
    let ui = cx.ui;
    let wide = cx.size.width >= 820.0;
    let col_w = if wide {
        (cx.size.width - 48.0) * 0.5
    } else {
        cx.size.width - 32.0
    };
    let left = sources_section(app, ui, col_w);
    let right = options_section(app, ui, col_w);
    let content: Element<'a, Msg> = if wide {
        row![
            container(left).width(Length::FillPortion(1)),
            container(right).width(Length::FillPortion(1)),
        ]
        .spacing(16)
        .into()
    } else {
        column![left, right].spacing(16).into()
    };
    ui.scroll(container(content).padding(16))
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

fn sources_section<'a>(app: &'a Archives, ui: Ui, col_w: f32) -> Element<'a, Msg> {
    let c = &app.create;
    let btns = row![
        ui.button(
            "Add files…",
            Kind::Plain,
            Some(Msg::Ask(Pick::CreateFiles)),
            false
        ),
        ui.button(
            "Add folder…",
            Kind::Plain,
            Some(Msg::Ask(Pick::CreateFolder)),
            false
        ),
        ui.button(
            "Clear",
            Kind::Plain,
            (!c.sources.is_empty()).then_some(Msg::CreateClearSources),
            false,
        ),
    ]
    .spacing(8);
    let list = source_rows(c, ui, col_w);
    let dest_label = ellipsize(
        &c.dest.to_string_lossy(),
        13.0,
        nexus_ui::ui_font(),
        (col_w - 130.0).max(100.0),
    );
    let dest_row = row![
        ui.muted("Save in:").size(13),
        ui.text(dest_label).size(13).width(Length::Fill),
        ui.button(
            "Choose…",
            Kind::Plain,
            Some(Msg::Ask(Pick::CreateDest)),
            false
        )
        .height(30),
    ]
    .spacing(8)
    .align_y(Alignment::Center);
    let can_create = !c.sources.is_empty() && !c.name.trim().is_empty();
    let create_btn = ui.button(
        "Create archive",
        Kind::Solid,
        can_create.then_some(Msg::StartCreate),
        false,
    );
    container(
        column![
            ui.heading("Sources and output"),
            btns,
            list,
            ui.rule(),
            ui.muted("Name").size(12),
            ui.text_field("Archive name", &c.name)
                .id(field_id())
                .on_input(Msg::CreateName),
            ui.muted("Format").size(12),
            ui.segmented(&FORMAT_LABELS, c.format_idx, Msg::CreateFormat, None),
            dest_row,
            row![Space::new().width(Length::Fill), create_btn],
        ]
        .spacing(12),
    )
    .into()
}

fn source_rows<'a>(c: &'a crate::app::CreateState, ui: Ui, col_w: f32) -> Element<'a, Msg> {
    let mut list = column![].spacing(4);
    if c.sources.is_empty() {
        list = list.push(
            ui.muted("Add files or a folder, or drop them into this window.")
                .size(13),
        );
        return list.into();
    }
    for (i, src) in c.sources.iter().enumerate() {
        let label = ellipsize(
            &src.to_string_lossy(),
            13.0,
            nexus_ui::ui_font(),
            (col_w - 84.0).max(120.0),
        );
        list = list.push(
            row![
                ui.text(label).size(13).width(Length::Fill),
                ui.button("×", Kind::Plain, Some(Msg::CreateRemoveSource(i)), false)
                    .width(32)
                    .height(28),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        );
    }
    list.into()
}

fn options_section<'a>(app: &'a Archives, ui: Ui, col_w: f32) -> Element<'a, Msg> {
    let c = &app.create;
    let format = app.current_format();
    let mut col = column![
        ui.heading("Options and profiles"),
        profiles_row(app, ui, col_w),
        ui.rule(),
        row![
            ui.muted(format!("Compression level: {}", level_name(c.level)))
                .size(13),
            Space::new().width(Length::Fill),
            ui.muted(format!("{}", c.level)).size(13),
        ],
        ui.slider(0..=9, u32::from(c.level), Msg::CreateLevel),
    ]
    .spacing(12);
    // A locked 7z is written by the library, which has none of these.
    if format.supports_solid() && c.password.is_empty() {
        col = col.push(seven_options(c, ui));
    }
    if format == Format::TarXz {
        col = col.push(threads_row(c.threads, ui));
    }
    if format.supports_password() {
        col = col.push(
            ui.text_field("Password (optional)", &c.password)
                .secure(true)
                .on_input(Msg::CreatePassword)
                .on_submit(Msg::StartCreate),
        );
        if format.supports_hidden_names() {
            col = col.push(
                row![
                    ui.text("Hide file names in 7z header").size(13),
                    Space::new().width(Length::Fill),
                    ui.toggle(
                        c.hide_names,
                        Some(Msg::CreateHideNames(!c.hide_names)),
                        false
                    ),
                ]
                .align_y(Alignment::Center),
            );
        }
    }
    col = col.push(split_and_par2(c, ui)).push(
        row![
            ui.text_field("Include globs (e.g. *.rs)", &c.include)
                .on_input(Msg::CreateInclude),
            ui.text_field("Exclude globs (e.g. *.tmp)", &c.exclude)
                .on_input(Msg::CreateExclude),
        ]
        .spacing(8),
    );
    if format.supports_comment() {
        col = col.push(
            ui.text_field("Archive comment (optional)", &c.comment)
                .on_input(Msg::CreateComment),
        );
    }
    col.into()
}

fn profiles_row<'a>(app: &'a Archives, ui: Ui, col_w: f32) -> Element<'a, Msg> {
    let mut chips = row![].spacing(4).align_y(Alignment::Center);
    let max_show = if col_w >= 400.0 { 4 } else { 2 };
    for (i, p) in app.profiles.list.iter().enumerate().take(max_show) {
        let on = i == app.create.profile_idx;
        let lbl = ellipsize(&p.name, 12.0, nexus_ui::ui_font(), 96.0);
        chips = chips.push(
            ui.button(
                lbl,
                if on { Kind::Solid } else { Kind::Plain },
                Some(Msg::PickProfile(i)),
                false,
            )
            .height(28),
        );
    }
    let can_del = app
        .profiles
        .list
        .get(app.create.profile_idx)
        .is_some_and(|p| !p.builtin);
    let actions = row![
        ui.button(
            "Save profile…",
            Kind::Plain,
            Some(Msg::AskSaveProfile),
            false
        )
        .height(28),
        ui.button(
            "Delete",
            Kind::Plain,
            can_del.then_some(Msg::DeleteProfile(app.create.profile_idx)),
            false,
        )
        .height(28),
    ]
    .spacing(8);
    column![chips, actions].spacing(8).into()
}

fn seven_options<'a>(c: &crate::app::CreateState, ui: Ui) -> Element<'a, Msg> {
    let dict_vals = [0u32, 4, 16, 64];
    let dict_sel = dict_vals.iter().position(|d| *d == c.dict_mb).unwrap_or(0);
    let dict_bar = ui.segmented(
        &["Auto", "4 MB", "16 MB", "64 MB"],
        dict_sel,
        move |i| Msg::CreateDict(dict_vals[i]),
        None,
    );
    column![
        row![
            ui.text("Solid archive").size(13),
            Space::new().width(Length::Fill),
            ui.toggle(c.solid, Some(Msg::CreateSolid(!c.solid)), false),
        ]
        .align_y(Alignment::Center),
        row![
            ui.muted("Dictionary").size(12),
            Space::new().width(Length::Fill),
            dict_bar,
        ]
        .align_y(Alignment::Center),
        threads_row(c.threads, ui),
    ]
    .spacing(8)
    .into()
}

fn threads_row<'a>(threads: u32, ui: Ui) -> Element<'a, Msg> {
    let vals = [0u32, 1, 2, 4, 8];
    let sel = vals.iter().position(|t| *t == threads).unwrap_or(0);
    let bar = ui.segmented(
        &["Auto", "1", "2", "4", "8"],
        sel,
        move |i| Msg::CreateThreads(vals[i]),
        None,
    );
    row![
        ui.muted("Threads").size(12),
        Space::new().width(Length::Fill),
        bar,
    ]
    .align_y(Alignment::Center)
    .into()
}

fn split_and_par2<'a>(c: &crate::app::CreateState, ui: Ui) -> Element<'a, Msg> {
    let split_sel = SPLIT_OPTIONS
        .iter()
        .position(|(_, v)| *v == c.split_mb)
        .unwrap_or(0);
    let split_labels: [&str; 5] = [
        SPLIT_OPTIONS[0].0,
        SPLIT_OPTIONS[1].0,
        SPLIT_OPTIONS[2].0,
        SPLIT_OPTIONS[3].0,
        SPLIT_OPTIONS[4].0,
    ];
    let par_sel = PAR2_OPTIONS
        .iter()
        .position(|(_, v)| *v == c.par2_pct)
        .unwrap_or(0);
    let par_labels: [&str; 4] = [
        PAR2_OPTIONS[0].0,
        PAR2_OPTIONS[1].0,
        PAR2_OPTIONS[2].0,
        PAR2_OPTIONS[3].0,
    ];
    let mut col = column![
        ui.muted("Split volumes").size(12),
        ui.segmented(
            &split_labels,
            split_sel,
            |i| Msg::CreateSplit(SPLIT_OPTIONS[i].1),
            None,
        ),
    ]
    .spacing(8);
    if c.split_mb == 0 {
        col = col
            .push(ui.muted("PAR2 recovery data").size(12))
            .push(ui.segmented(
                &par_labels,
                par_sel,
                |i| Msg::CreatePar2(PAR2_OPTIONS[i].1),
                None,
            ));
    }
    col.into()
}

fn level_name(level: u8) -> &'static str {
    match level {
        0 => "Store",
        1..=3 => "Fast",
        4..=6 => "Normal",
        7..=8 => "Maximum",
        _ => "Ultra",
    }
}
