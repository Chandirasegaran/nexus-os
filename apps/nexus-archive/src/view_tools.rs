//! Tools page: test archive, compute/verify checksums, convert format,
//! repair damaged zip, PAR2 recovery, and zip comment.

use crate::app::{Archives, Msg, Pick};
use crate::model;
use crate::view::ellipsize;
use iced::widget::{Space, column, container, row};
use iced::{Alignment, Element, Length};
use nexus_app::{Cx, Kind, Ui};
use nexus_fs::archive::Format;

const FORMAT_LABELS: [&str; 5] = ["zip", "7z", "tar.gz", "tar.xz", "tar.zst"];
const PAR2_PCTS: [u8; 3] = [5, 10, 15];

pub fn tools_page<'a>(app: &'a Archives, cx: &'a Cx<Msg>) -> Element<'a, Msg> {
    let ui = cx.ui;
    let wide = cx.size.width >= 820.0;
    let col_w = if wide {
        (cx.size.width - 48.0) * 0.5
    } else {
        cx.size.width - 32.0
    };
    let target = target_bar(app, ui, cx.size.width);
    let left = integrity_and_checksums(app, ui, col_w);
    let right = convert_and_repair(app, ui, col_w);
    let body: Element<'a, Msg> = if wide {
        row![
            container(left).width(Length::FillPortion(1)),
            container(right).width(Length::FillPortion(1)),
        ]
        .spacing(16)
        .into()
    } else {
        column![left, right].spacing(16).into()
    };
    ui.scroll(container(column![target, body].spacing(16)).padding(16))
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

fn target_bar<'a>(app: &'a Archives, ui: Ui, width: f32) -> Element<'a, Msg> {
    let target = app.tools.target.as_ref().or(app.path.as_ref());
    let label = match target {
        Some(p) => ellipsize(
            &p.to_string_lossy(),
            13.0,
            nexus_ui::ui_font(),
            (width - 210.0).max(120.0),
        ),
        None => "No archive chosen. Open or pick an archive to run tools.".into(),
    };
    let bar = row![
        ui.text(label).size(13).width(Length::Fill),
        ui.button(
            "Choose archive…",
            Kind::Plain,
            Some(Msg::Ask(Pick::ToolsTarget)),
            false
        ),
    ]
    .spacing(8)
    .align_y(Alignment::Center);
    ui.well(bar.padding(12), 12.0).into()
}

fn integrity_and_checksums<'a>(app: &'a Archives, ui: Ui, col_w: f32) -> Element<'a, Msg> {
    let has = app.tools.target.is_some() || app.path.is_some();
    let t = &app.tools;
    let mut col = column![
        ui.heading("Integrity and checksums"),
        row![
            ui.button(
                "Test archive",
                Kind::Solid,
                has.then_some(Msg::TestArchive),
                false,
            ),
            ui.button(
                "Compute checksums",
                Kind::Plain,
                (has && !t.checksum_loading).then_some(Msg::ComputeChecksums(None)),
                false,
            ),
        ]
        .spacing(8),
    ]
    .spacing(12);
    if let Some(note) = &t.note {
        col = col.push(ui.text(note.as_str()).size(13));
    }
    if t.checksum_loading {
        col = col.push(ui.muted("Computing checksums…").size(13));
    } else if let Some(err) = &t.checksum_error {
        col = col.push(ui.muted(err.as_str()).size(13));
    } else if let Some((label, sums)) = &t.checksums {
        col = col
            .push(
                ui.muted(format!("{label} ({})", model::size(sums.bytes)))
                    .size(12),
            )
            .push(hash_row("CRC32", &sums.crc32, ui, col_w))
            .push(hash_row("MD5", &sums.md5, ui, col_w))
            .push(hash_row("SHA-256", &sums.sha256, ui, col_w))
            .push(hash_row("SHA-512", &sums.sha512, ui, col_w))
            .push(verify_row(t, sums, ui));
    }
    col.into()
}

fn hash_row<'a>(name: &'a str, val: &str, ui: Ui, col_w: f32) -> Element<'a, Msg> {
    let shown = ellipsize(val, 12.0, nexus_ui::mono(), (col_w - 170.0).max(100.0));
    row![
        ui.muted(name).size(12).width(64),
        ui.text(shown)
            .font(nexus_ui::mono())
            .size(12)
            .width(Length::Fill),
        ui.button(
            "Copy",
            Kind::Plain,
            Some(Msg::CopyHash(val.to_owned())),
            false
        )
        .height(26),
    ]
    .spacing(8)
    .align_y(Alignment::Center)
    .into()
}

fn verify_row<'a>(
    t: &'a crate::app::ToolsState,
    sums: &nexus_fs::archive::Checksums,
    ui: Ui,
) -> Element<'a, Msg> {
    let states = ui.states();
    let verdict: Element<'a, Msg> = if t.verify_hash.trim().is_empty() {
        ui.muted("Paste a hash to verify").size(12).into()
    } else if sums.matches(&t.verify_hash) {
        iced::widget::text("Matches")
            .size(12)
            .color(states.charge)
            .into()
    } else {
        iced::widget::text("Does not match")
            .size(12)
            .color(states.low)
            .into()
    };
    column![
        ui.text_field(
            "Paste expected CRC32, MD5, SHA-256 or SHA-512",
            &t.verify_hash
        )
        .on_input(Msg::VerifyHash),
        verdict,
    ]
    .spacing(4)
    .into()
}

fn convert_and_repair<'a>(app: &'a Archives, ui: Ui, _col_w: f32) -> Element<'a, Msg> {
    let target = app.tools.target.as_ref().or(app.path.as_ref());
    let has = target.is_some();
    let is_zip = target
        .and_then(|p| p.extension())
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("zip"));
    column![
        convert_card(&app.tools, has, ui),
        ui.rule(),
        repair_card(&app.tools, has, is_zip, ui),
    ]
    .spacing(16)
    .into()
}

fn convert_card<'a>(t: &'a crate::app::ToolsState, has: bool, ui: Ui) -> Element<'a, Msg> {
    let fmt = Format::ALL[t.convert_format.min(Format::ALL.len() - 1)];
    let split_vals = [0u64, 10, 100];
    let split_sel = split_vals
        .iter()
        .position(|v| *v == t.convert_split_mb)
        .unwrap_or(0);
    let mut convert = column![
        ui.heading("Convert archive"),
        ui.segmented(&FORMAT_LABELS, t.convert_format, Msg::ConvertFormat, None),
        row![
            ui.muted(format!("Level {}", t.convert_level)).size(12),
            Space::new().width(Length::Fill),
            ui.segmented(
                &["Single", "10 MB", "100 MB"],
                split_sel,
                move |i| Msg::ConvertSplit(split_vals[i]),
                None,
            ),
        ]
        .align_y(Alignment::Center),
        ui.slider(0..=9, u32::from(t.convert_level), Msg::ConvertLevel),
    ]
    .spacing(8);
    if fmt.supports_solid() && t.convert_password.is_empty() {
        convert = convert.push(
            row![
                ui.text("Solid 7z").size(13),
                Space::new().width(Length::Fill),
                ui.toggle(
                    t.convert_solid,
                    Some(Msg::ConvertSolid(!t.convert_solid)),
                    false
                ),
            ]
            .align_y(Alignment::Center),
        );
    }
    if fmt.supports_password() {
        convert = convert.push(
            ui.muted("Without a new password the copy is not locked.")
                .size(12),
        );
        convert = convert.push(
            ui.text_field("New password (optional)", &t.convert_password)
                .secure(true)
                .on_input(Msg::ConvertPassword),
        );
    }
    convert = convert.push(
        row![
            ui.button(
                "Convert",
                Kind::Plain,
                has.then_some(Msg::StartConvert),
                false
            ),
            ui.button(
                "Convert to…",
                Kind::Plain,
                has.then_some(Msg::Ask(Pick::ConvertDest)),
                false,
            ),
        ]
        .spacing(8),
    );
    convert.into()
}

fn repair_card<'a>(
    t: &'a crate::app::ToolsState,
    has: bool,
    is_zip: bool,
    ui: Ui,
) -> Element<'a, Msg> {
    let par_sel = PAR2_PCTS.iter().position(|p| *p == t.par2_pct).unwrap_or(1);
    let repair = column![
        ui.heading("Repair and PAR2 recovery"),
        row![
            ui.button(
                "Repair zip",
                Kind::Plain,
                is_zip.then_some(Msg::RepairZip),
                false
            ),
            ui.button(
                "Pick damaged zip…",
                Kind::Plain,
                Some(Msg::Ask(Pick::RepairTarget)),
                false,
            ),
            ui.button(
                "Edit zip comment…",
                Kind::Plain,
                is_zip.then_some(Msg::AskComment),
                false,
            ),
        ]
        .spacing(8),
        row![
            ui.muted("PAR2 redundancy:").size(12),
            Space::new().width(Length::Fill),
            ui.segmented(
                &["5%", "10%", "15%"],
                par_sel,
                move |i| Msg::Par2Redundancy(PAR2_PCTS[i]),
                None,
            ),
        ]
        .align_y(Alignment::Center),
        row![
            ui.button(
                "Create PAR2",
                Kind::Plain,
                has.then_some(Msg::Par2Create),
                false
            ),
            ui.button(
                "Verify PAR2",
                Kind::Plain,
                has.then_some(Msg::Par2Verify),
                false
            ),
        ]
        .spacing(8),
        row![
            ui.button(
                "Repair PAR2",
                Kind::Plain,
                has.then_some(Msg::Par2Repair),
                false
            ),
            ui.button(
                "Pick .par2…",
                Kind::Plain,
                Some(Msg::Ask(Pick::Par2Target)),
                false
            ),
        ]
        .spacing(8),
    ]
    .spacing(8);
    repair.into()
}
