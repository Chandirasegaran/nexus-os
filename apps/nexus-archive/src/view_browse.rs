//! Browse page: empty state, search & filters, overwrite policy, save-back prompt,
//! and virtualized file listing with right-aligned numeric columns and ellipsis names.

use crate::actions::{list_id, search_id};
use crate::app::{Archives, Msg, Pick, ROW};
use crate::model::{self, FilterKind, Row};
use crate::view::ellipsize;
use iced::widget::{Space, column, container, mouse_area, row, scrollable, text};
use iced::{Alignment, Border, Element, Length};
use nexus_app::{Cx, Kind, Ui, search};
use nexus_fs::archive::Overwrite;
use nexus_ui::glyph;

const SPARE: usize = 6;

pub fn browse_page<'a>(app: &'a Archives, cx: &'a Cx<Msg>) -> Element<'a, Msg> {
    let ui = cx.ui;
    if app.path.is_none() {
        return empty_browse(ui);
    }
    let mut col = column![
        toolbar(app, ui, cx.size.width),
        filter_bar(app, ui, cx.size.width),
        status_line(app, ui, cx.size.width),
    ];
    if let Some(opened) = &app.save_back_prompt {
        col = col.push(save_back_banner(ui, opened, cx.size.width));
    }
    col = col.push(ui.rule()).push(file_list(app, ui, cx.size.width));
    col.width(Length::Fill).height(Length::Fill).into()
}

fn empty_browse<'a>(ui: Ui) -> Element<'a, Msg> {
    let buttons = row![
        ui.button(
            "Open archive",
            Kind::Solid,
            Some(Msg::Ask(Pick::Open)),
            false
        ),
        ui.button(
            "Pack files",
            Kind::Plain,
            Some(Msg::Ask(Pick::CreateFiles)),
            false
        ),
        ui.button(
            "Pack folder",
            Kind::Plain,
            Some(Msg::Ask(Pick::CreateFolder)),
            false
        ),
    ]
    .spacing(8);
    let body = column![
        ui.heading("Archives"),
        ui.muted("Open an archive to inspect or unpack, or pack files into a new one.")
            .size(13),
        buttons,
        ui.muted("You can also drop files or archives into this window.")
            .size(12),
    ]
    .spacing(12)
    .align_x(Alignment::Center);
    container(body).center(Length::Fill).padding(24).into()
}

fn toolbar<'a>(app: &'a Archives, ui: Ui, width: f32) -> Element<'a, Msg> {
    let ready = !app.loading && app.error.is_none();
    let chosen = !app.chosen.is_empty();
    let unpack_label = if chosen {
        format!("Unpack {}", app.chosen.len())
    } else if !app.glob_filter.trim().is_empty() {
        "Unpack matching".into()
    } else {
        "Unpack all".into()
    };
    let mut bar = row![
        search(ui, search_id(), "Search files", &app.query, Msg::Search)
            .size(14)
            .padding([8, 12]),
        ui.button(
            unpack_label,
            Kind::Solid,
            ready.then_some(Msg::Unpack(chosen)),
            false,
        ),
    ]
    .spacing(8)
    .align_y(Alignment::Center);
    if width >= 620.0 {
        bar = bar.push(ui.button(
            "Unpack to…",
            Kind::Plain,
            ready.then_some(Msg::Ask(Pick::UnpackTo)),
            false,
        ));
    }
    if width >= 820.0 && app.listing.writable {
        bar = bar.push(ui.button(
            "Add…",
            Kind::Plain,
            ready.then_some(Msg::Ask(Pick::AddToArchive)),
            false,
        ));
    }
    bar = bar.push(ui.button("Actions ▾", Kind::Plain, Some(Msg::BrowseMenu), false));
    container(bar).padding([12, 16]).into()
}

fn filter_bar<'a>(app: &'a Archives, ui: Ui, width: f32) -> Element<'a, Msg> {
    let labels: [&str; 7] = [
        FilterKind::All.label(),
        FilterKind::Files.label(),
        FilterKind::Folders.label(),
        FilterKind::Documents.label(),
        FilterKind::Images.label(),
        FilterKind::Code.label(),
        FilterKind::Archives.label(),
    ];
    let sel_filter = FilterKind::ALL
        .iter()
        .position(|f| *f == app.filter)
        .unwrap_or(0);
    let filters = ui.segmented(
        if width >= 740.0 {
            &labels
        } else {
            &labels[..4]
        },
        sel_filter.min(if width >= 740.0 { 6 } else { 3 }),
        |i| Msg::Filter(FilterKind::ALL[i]),
        None,
    );
    let ow_labels: [&str; 4] = ["Ask", "All", "Newer", "Rename"];
    let ow_sel = Overwrite::ALL
        .iter()
        .position(|o| *o == app.overwrite)
        .unwrap_or(3);
    let mut line = row![filters].spacing(8).align_y(Alignment::Center);
    if width >= 880.0 {
        line = line.push(
            ui.text_field("Names (*.rs)", &app.glob_filter)
                .on_input(Msg::GlobFilter)
                .width(120),
        );
    }
    line = line.push(Space::new().width(Length::Fill));
    if width >= 660.0 {
        line = line.push(ui.muted("On clash:").size(12));
    }
    line = line.push(ui.segmented(
        &ow_labels,
        ow_sel,
        |i| Msg::Overwrite(Overwrite::ALL[i]),
        None,
    ));
    container(line).padding([0, 16]).into()
}

fn status_line<'a>(app: &'a Archives, ui: Ui, width: f32) -> Element<'a, Msg> {
    let mut line = row![].spacing(8).align_y(Alignment::Center).height(32);
    if !app.folder.as_os_str().is_empty() && app.query.is_empty() {
        let crumb = ellipsize(
            &app.folder.to_string_lossy(),
            13.0,
            nexus_ui::ui_font(),
            (width - 140.0).max(120.0),
        );
        line = line
            .push(
                ui.button("Up", Kind::Plain, Some(Msg::Up), false)
                    .height(28),
            )
            .push(ui.muted(crumb).size(13));
    } else {
        let summary = build_summary(app);
        let text = ellipsize(
            &summary,
            13.0,
            nexus_ui::ui_font(),
            (width - 140.0).max(140.0),
        );
        line = line.push(ui.muted(text).size(13));
    }
    container(line).padding([4, 16]).into()
}

fn build_summary(app: &Archives) -> String {
    let n = app.listing.items.iter().filter(|i| !i.dir).count();
    let total: u64 = app.listing.items.iter().map(|i| i.size).sum();
    let mut parts = vec![format!("{n} files")];
    if total > 0 {
        parts.push(model::size(total));
    }
    if app.listing.volumes > 1 {
        parts.push(format!("{} volumes", app.listing.volumes));
    }
    if app.listing.locked {
        parts.push("password protected".into());
    }
    if !app.listing.writable {
        parts.push("read-only".into());
    }
    if app.listing.refused > 0 {
        let names = if app.listing.refused == 1 {
            "name"
        } else {
            "names"
        };
        parts.push(format!("{} unsafe {names} refused", app.listing.refused));
    }
    if app.listing.cut {
        parts.push("list truncated; unpack all for rest".into());
    }
    parts.join(" · ")
}

fn save_back_banner<'a>(
    ui: Ui,
    opened: &crate::worker::OpenedFile,
    width: f32,
) -> Element<'a, Msg> {
    let name = opened
        .entry
        .file_name()
        .unwrap_or_default()
        .to_string_lossy();
    let msg = ellipsize(
        &format!("{name} was changed outside. Save it back into the archive?"),
        13.0,
        nexus_ui::ui_font(),
        (width - 220.0).max(120.0),
    );
    let bar = row![
        ui.text(msg).size(13),
        Space::new().width(Length::Fill),
        ui.button("Ignore", Kind::Plain, Some(Msg::SaveBack(false)), false)
            .height(28),
        ui.button("Save back", Kind::Solid, Some(Msg::SaveBack(true)), false)
            .height(28),
    ]
    .spacing(8)
    .align_y(Alignment::Center);
    ui.well(bar.padding([8, 16]), 0.0)
        .width(Length::Fill)
        .into()
}

fn file_list<'a>(app: &'a Archives, ui: Ui, width: f32) -> Element<'a, Msg> {
    if app.loading {
        return centered_note(ui, "Reading archive…");
    }
    if let Some(why) = &app.error {
        return centered_note(ui, why.as_str());
    }
    if app.rows.is_empty() {
        let msg = if app.query.is_empty()
            && app.filter == FilterKind::All
            && app.glob_filter.is_empty()
        {
            "This folder is empty."
        } else {
            "No matching entries found."
        };
        return centered_note(ui, msg);
    }
    let show_crc = width >= 780.0;
    let show_date = width >= 600.0;
    let meta_width =
        84.0 + if show_crc { 92.0 } else { 0.0 } + if show_date { 100.0 } else { 0.0 } + 96.0;
    let name_room = (width - meta_width).max(120.0);
    let header = table_header(ui, show_crc, show_date);
    let first = ((app.scroll / ROW) as usize).saturating_sub(SPARE);
    let count = (app.view_height / ROW) as usize + 2 * SPARE;
    let last = (first + count).min(app.rows.len());
    let first = first.min(last);
    let mut list = column![Space::new().height(first as f32 * ROW)];
    for (i, r) in app.rows.iter().enumerate().take(last).skip(first) {
        list = list.push(table_row(app, ui, i, r, name_room, show_crc, show_date));
    }
    list = list.push(Space::new().height((app.rows.len() - last) as f32 * ROW));
    let scroll: scrollable::Scrollable<'a, Msg> = ui
        .scroll(container(list).padding([0, 16]))
        .id(list_id())
        .height(Length::Fill)
        .on_scroll(|v| Msg::Scrolled(v.absolute_offset().y, v.bounds().height));
    column![header, scroll].height(Length::Fill).into()
}

fn table_header<'a>(ui: Ui, show_crc: bool, show_date: bool) -> Element<'a, Msg> {
    let mut head = row![
        Space::new().width(64),
        ui.muted("Name").size(12).width(Length::Fill),
    ]
    .spacing(8)
    .align_y(Alignment::Center)
    .height(28);
    if show_crc {
        head = head.push(ui.muted("CRC32").size(12).width(80).align_x(Alignment::End));
    }
    if show_date {
        head = head.push(
            ui.muted("Modified")
                .size(12)
                .width(92)
                .align_x(Alignment::End),
        );
    }
    head = head.push(ui.muted("Size").size(12).width(80).align_x(Alignment::End));
    container(head).padding([0, 16]).into()
}

fn table_row<'a>(
    app: &'a Archives,
    ui: Ui,
    i: usize,
    r: &'a Row,
    name_room: f32,
    show_crc: bool,
    show_date: bool,
) -> Element<'a, Msg> {
    let chosen = app.chosen.contains(&r.path);
    let focused = i == app.at;
    let tick = tick_box(ui, i, chosen);
    let line = row_columns(ui, r, name_room, show_crc, show_date);
    let body = mouse_area(container(line).center_y(ROW).padding([0, 4]))
        .on_press(Msg::Click(i))
        .on_double_click(Msg::Activate(i))
        .on_right_press(Msg::RowMenu(i));
    let accent = ui.accent();
    let fill = focused.then(|| ui.panel_fill());
    container(row![tick, body].spacing(8).align_y(Alignment::Center))
        .height(ROW)
        .padding([0, 4])
        .style(move |_| container::Style {
            background: fill.map(Into::into),
            border: Border {
                radius: 8.0.into(),
                width: if focused { 1.0 } else { 0.0 },
                color: accent.scale_alpha(0.5),
            },
            ..container::Style::default()
        })
        .into()
}

/// A small square that shows whether the row is chosen, on any row colour.
fn tick_box<'a>(ui: Ui, i: usize, chosen: bool) -> Element<'a, Msg> {
    let (accent, mute) = (ui.accent(), ui.mute());
    let mark = chosen.then(|| glyph::line(glyph::CHECK, 14.0, accent));
    let square = container(match mark {
        Some(mark) => Element::from(mark),
        None => Space::new().into(),
    })
    .center_x(18)
    .center_y(18)
    .style(move |_| container::Style {
        border: Border {
            radius: 4.0.into(),
            width: 1.0,
            color: if chosen {
                accent
            } else {
                mute.scale_alpha(0.6)
            },
        },
        ..container::Style::default()
    });
    mouse_area(container(square).center_x(32).center_y(ROW))
        .on_press(Msg::Choose(i))
        .into()
}

fn row_columns<'a>(
    ui: Ui,
    r: &'a Row,
    name_room: f32,
    show_crc: bool,
    show_date: bool,
) -> Element<'a, Msg> {
    let icon = glyph::line(
        row_glyph(r),
        16.0,
        if r.dir { ui.accent() } else { ui.mute() },
    );
    let display = if r.dir {
        format!("{}/", r.name)
    } else {
        r.name.clone()
    };
    let fitted_name = ellipsize(&display, 14.0, nexus_ui::ui_font(), name_room);
    let mut line = row![
        icon,
        container(
            ui.text(fitted_name)
                .size(14)
                .shaping(text::Shaping::Advanced)
                .wrapping(text::Wrapping::None)
        )
        .width(Length::Fill)
        .clip(true),
    ]
    .spacing(8)
    .align_y(Alignment::Center);
    if show_crc {
        line = line.push(
            ui.muted(model::format_crc(r.crc32))
                .font(nexus_ui::mono())
                .size(12)
                .width(80)
                .align_x(Alignment::End),
        );
    }
    if show_date {
        let when = r
            .mtime
            .and_then(|t| chrono::DateTime::from_timestamp(t, 0))
            .map(|d| {
                d.with_timezone(&chrono::Local)
                    .format("%Y-%m-%d")
                    .to_string()
            })
            .unwrap_or_default();
        line = line.push(ui.muted(when).size(12).width(92).align_x(Alignment::End));
    }
    let size_text = if r.size > 0 || !r.dir {
        model::size(r.size)
    } else {
        String::new()
    };
    line.push(
        ui.muted(size_text)
            .size(12)
            .width(80)
            .align_x(Alignment::End),
    )
    .into()
}

fn row_glyph(r: &Row) -> &'static str {
    if r.dir {
        return glyph::FOLDER;
    }
    let ext = r
        .path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    match ext.as_str() {
        "png" | "jpg" | "jpeg" | "webp" | "gif" | "svg" => glyph::IMAGE,
        "mp3" | "wav" | "ogg" | "flac" => glyph::AUDIO,
        _ => glyph::TEXT,
    }
}

fn centered_note<'a>(ui: Ui, words: impl text::IntoFragment<'a>) -> Element<'a, Msg> {
    container(ui.muted(words).size(14))
        .center(Length::Fill)
        .padding(24)
        .into()
}
