//! Queue page: running, paused, queued, and finished jobs with pause/resume, stop, and reorder.

use crate::app::{Archives, Msg};
use crate::model::{self, Page};
use crate::queue::{JobStatus, QueueEntry};
use crate::view::ellipsize;
use iced::widget::{Space, column, container, row, text};
use iced::{Alignment, Border, Element, Length};
use nexus_app::{Cx, Kind, Ui};

pub fn queue_page<'a>(app: &'a Archives, cx: &'a Cx<Msg>) -> Element<'a, Msg> {
    let ui = cx.ui;
    if app.queue.entries.is_empty() {
        let empty = column![
            ui.heading("Job queue"),
            ui.muted(
                "No jobs yet. Extract, pack, test, or convert an archive to manage jobs here."
            )
            .size(13),
            ui.button(
                "Go to Browse",
                Kind::Solid,
                Some(Msg::Page(Page::Browse)),
                false
            ),
        ]
        .spacing(12)
        .align_x(Alignment::Center);
        return container(empty).center(Length::Fill).padding(24).into();
    }
    let has_done = app
        .queue
        .entries
        .iter()
        .any(|e| !e.status.active() && e.status != JobStatus::Queued);
    let head = row![
        ui.heading("Job queue"),
        Space::new().width(Length::Fill),
        ui.button(
            "Clear finished",
            Kind::Plain,
            has_done.then_some(Msg::ClearQueue),
            false,
        )
        .height(30),
    ]
    .align_y(Alignment::Center);
    let mut list = column![].spacing(8);
    for entry in &app.queue.entries {
        list = list.push(job_card(entry, ui, cx.size.width));
    }
    container(column![head, ui.scroll(list)].spacing(12))
        .padding(16)
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

fn job_card<'a>(entry: &'a QueueEntry, ui: Ui, width: f32) -> Element<'a, Msg> {
    let states = ui.states();
    let badge_color = match entry.status {
        JobStatus::Running => ui.accent(),
        JobStatus::Paused => states.saver,
        JobStatus::Done => states.charge,
        JobStatus::Failed => states.low,
        JobStatus::Queued | JobStatus::Stopped => ui.mute(),
    };
    let title = ellipsize(
        &entry.title,
        14.0,
        nexus_ui::ui_font(),
        (width - 260.0).max(140.0),
    );
    let top = row![
        ui.text(title).size(14).width(Length::Fill),
        text(entry.status.label()).size(12).color(badge_color),
    ]
    .spacing(8)
    .align_y(Alignment::Center);
    let mut col = column![top].spacing(8);
    if entry.status.active() {
        let p = &entry.progress;
        let pct = if p.bytes > 0 && p.bytes_done <= p.bytes {
            ((p.bytes_done * 100) / p.bytes).clamp(1, 100) as u16
        } else {
            10
        };
        let accent = ui.accent();
        let bar = ui
            .well(
                row![
                    container(Space::new().height(8))
                        .width(Length::FillPortion(pct))
                        .style(move |_| container::Style {
                            background: Some(accent.into()),
                            border: Border {
                                radius: 4.0.into(),
                                ..Border::default()
                            },
                            ..container::Style::default()
                        }),
                    Space::new().width(Length::FillPortion((100 - pct).max(1))),
                ],
                4.0,
            )
            .width(Length::Fill)
            .height(8);
        let detail = format!(
            "{} / {} ({} files)",
            model::size(p.bytes_done),
            model::size(p.bytes),
            p.files_done
        );
        col = col.push(bar).push(ui.muted(detail).size(12));
    } else if !entry.summary.is_empty() {
        col = col.push(ui.muted(entry.summary.as_str()).size(12));
    }
    col = col.push(job_actions(entry, ui));
    ui.well(col.padding(12), 12.0).width(Length::Fill).into()
}

fn job_actions<'a>(entry: &'a QueueEntry, ui: Ui) -> Element<'a, Msg> {
    let mut btns = row![Space::new().width(Length::Fill)].spacing(8);
    match entry.status {
        JobStatus::Running | JobStatus::Paused => {
            let lbl = if entry.status == JobStatus::Paused {
                "Resume"
            } else {
                "Pause"
            };
            btns = btns
                .push(
                    ui.button(lbl, Kind::Solid, Some(Msg::PauseJob(entry.id)), false)
                        .height(28),
                )
                .push(
                    ui.button("Stop", Kind::Plain, Some(Msg::CancelJob(entry.id)), false)
                        .height(28),
                );
        }
        JobStatus::Queued => {
            btns = btns
                .push(
                    ui.button(
                        "Move up",
                        Kind::Plain,
                        Some(Msg::MoveJobUp(entry.id)),
                        false,
                    )
                    .height(28),
                )
                .push(
                    ui.button("Remove", Kind::Plain, Some(Msg::RemoveJob(entry.id)), false)
                        .height(28),
                );
        }
        JobStatus::Done => {
            if let Some(p) = &entry.made {
                btns = btns.push(
                    ui.button(
                        "Show",
                        Kind::Plain,
                        Some(Msg::ShowMade(Some(p.clone()))),
                        false,
                    )
                    .height(28),
                );
            }
        }
        _ => {}
    }
    btns.into()
}
