//! Shared view building blocks and top-level page dispatch.

pub mod installed;
pub mod sheet;
pub mod store;
pub mod updates;

use crate::app::{Apps, Msg, SEARCH};
use iced::{
    Alignment, Element, Length,
    widget::{Space, column, container, row, text},
};
use nexus_app::Cx;
use nexus_apps::{jobs::Item, model};
use nexus_ui::{Kind, Ui, bold};

pub fn heading<'a>(ui: Ui, words: impl Into<String>) -> Element<'a, Msg> {
    text(words.into())
        .size(16)
        .font(bold())
        .color(ui.ink())
        .into()
}

pub fn body_text<'a>(ui: Ui, words: impl Into<String>) -> Element<'a, Msg> {
    ui.text(words.into()).size(14).into()
}

pub fn muted_line<'a>(ui: Ui, words: impl Into<String>) -> Element<'a, Msg> {
    ui.muted(words.into()).size(12).into()
}

pub fn empty_state<'a>(
    ui: Ui,
    words: &'a str,
    detail: Option<&'a str>,
    action: Option<(&'a str, Kind, Msg)>,
) -> Element<'a, Msg> {
    let mut col = column![ui.text(words).size(14)]
        .spacing(8)
        .align_x(Alignment::Center);
    if let Some(d) = detail {
        col = col.push(ui.muted(d).size(12));
    }
    if let Some((label, kind, msg)) = action {
        col = col.push(ui.button(label, kind, Some(msg), false));
    }
    container(col).center(Length::Fill).padding(24).into()
}

pub fn two_lines<'a>(ui: Ui, name: &str, detail: &str, max_name: usize) -> Element<'a, Msg> {
    let name = model::truncate_ellipsis(name, max_name);
    let mut lines = column![ui.text(name).size(14).wrapping(text::Wrapping::None)];
    if !detail.is_empty() {
        let detail = model::truncate_ellipsis(detail, max_name + 28);
        lines = lines.push(ui.muted(detail).size(12).wrapping(text::Wrapping::None));
    }
    container(lines.spacing(4))
        .width(Length::Fill)
        .clip(true)
        .into()
}

pub fn size_cell<'a>(ui: Ui, kb: u64) -> Element<'a, Msg> {
    container(ui.muted(model::size(kb)).size(12))
        .width(72)
        .align_x(Alignment::End)
        .into()
}

pub fn row_card<'a>(
    ui: Ui,
    at: usize,
    selected: bool,
    focused: bool,
    left: Element<'a, Msg>,
    right: Element<'a, Msg>,
) -> Element<'a, Msg> {
    // The ring goes round the whole row, buttons and all, not round its text.
    let clickable = ui
        .tile_button(
            container(left).center_y(Length::Fill),
            Some(Msg::Select(at)),
            false,
            false,
        )
        .width(Length::Fill)
        .height(Length::Fill);
    let inner = row![clickable, right]
        .spacing(12)
        .align_y(Alignment::Center);
    let fill = selected.then(|| ui.hover().into());
    container(inner)
        .padding([4, 8])
        .height(56)
        .width(Length::Fill)
        .style(move |_| container::Style {
            background: fill,
            border: iced::Border {
                radius: 8.0.into(),
                width: match (selected, focused) {
                    (_, true) => 2.0,
                    (true, false) => 1.0,
                    _ => 0.0,
                },
                color: if focused { ui.ink() } else { ui.line() },
            },
            ..container::Style::default()
        })
        .into()
}

impl Apps {
    pub fn control_button<'a>(
        &self,
        ui: Ui,
        label: &'a str,
        kind: Kind,
        msg: Msg,
    ) -> Element<'a, Msg> {
        let at = self.ring.and_then(|i| self.controls().into_iter().nth(i));
        let focused = at.is_some_and(|m| same(&m, &msg));
        ui.button(label, kind, Some(msg), focused).into()
    }

    pub fn search_bar<'a>(&self, ui: Ui, hint: &str) -> Element<'a, Msg> {
        nexus_app::search(ui, SEARCH, hint, &self.query, Msg::Search).into()
    }

    pub fn page_view<'a>(&'a self, cx: &'a Cx<Msg>) -> Element<'a, Msg> {
        let ui = cx.ui;
        let mut page = column![].spacing(12).padding(16);
        if let Some(banner) = self.status_banner(ui) {
            page = page.push(banner);
        }
        for job in self.jobs.iter().filter(|j| j.active()) {
            page = page.push(self.activity(cx, job));
        }
        page = match self.page {
            0 => installed::view(self, cx, page),
            1 => updates::view(self, cx, page),
            _ => store::view(self, cx, page),
        };
        page.into()
    }

    fn status_banner<'a>(&'a self, ui: Ui) -> Option<Element<'a, Msg>> {
        if self.status.busy && !self.jobs.iter().any(Item::active) {
            let bar = row![
                ui.text("Another install is running\u{2026}")
                    .size(14)
                    .width(Length::Fill),
            ]
            .spacing(12)
            .align_y(Alignment::Center);
            return Some(
                ui.well(bar.padding([8, 12]), 8.0)
                    .width(Length::Fill)
                    .into(),
            );
        }
        if self.status.repaired.is_empty() && !self.status.restart_needed {
            return None;
        }
        let words = if self.status.repaired.is_empty() {
            "Restart the computer to finish updating."
        } else {
            self.status.repaired.as_str()
        };
        let bar = row![
            ui.text(words).size(14).width(Length::Fill),
            self.control_button(ui, "Got it", Kind::Plain, Msg::SeenRepair),
        ]
        .spacing(12)
        .align_y(Alignment::Center);
        Some(
            ui.well(bar.padding([8, 12]), 8.0)
                .width(Length::Fill)
                .into(),
        )
    }
}

/// A thin bar: how far, or moving when there is no number.
pub fn bar<'a>(cx: &Cx<Msg>, percent: Option<u32>, phase: f32) -> Element<'a, Msg> {
    let ui = cx.ui;
    let (before, filled) = match percent {
        Some(p) => (0, p.min(100) as u16),
        None if cx.reduce_motion => (35, 30),
        None => ((phase.fract() * 70.0) as u16, 30),
    };
    let part = |n: u16, fill: Option<iced::Color>| {
        container(Space::new().height(6))
            .width(Length::FillPortion(n.max(1)))
            .style(move |_| container::Style {
                background: fill.map(Into::into),
                ..container::Style::default()
            })
    };
    let mut parts = row![];
    if before > 0 {
        parts = parts.push(part(before, None));
    }
    if filled > 0 {
        parts = parts.push(part(filled, Some(ui.accent())));
    }
    if before + filled < 100 {
        parts = parts.push(part(100 - before - filled, None));
    }
    container(parts)
        .style(move |_| container::Style {
            background: Some(ui.line().into()),
            ..container::Style::default()
        })
        .into()
}

impl Apps {
    /// A job's line at the top of every page.
    fn activity<'a>(&'a self, cx: &'a Cx<Msg>, job: &'a Item) -> Element<'a, Msg> {
        let ui = cx.ui;
        let doing = job.doing();
        let mut words = column![ui.text(doing.clone()).size(14)].spacing(4);
        let line = job.line();
        if line != doing {
            words = words.push(muted_line(ui, line));
        }
        words = words.push(bar(cx, job.percent(), self.phase));
        let inner = row![
            words.width(Length::Fill),
            self.control_button(ui, "Show", Kind::Plain, Msg::Show(job.id)),
        ]
        .spacing(12)
        .align_y(Alignment::Center);
        ui.well(inner.padding([8, 12]), 8.0)
            .width(Length::Fill)
            .into()
    }
}

/// Whether two messages are the same button.
pub fn same(a: &Msg, b: &Msg) -> bool {
    match (a, b) {
        (Msg::BySize(x), Msg::BySize(y)) => x == y,
        (Msg::Group(x), Msg::Group(y)) | (Msg::Choose(x), Msg::Choose(y)) => x == y,
        (Msg::Run(x, ..), Msg::Run(y, ..)) => x == y,
        (Msg::Show(x), Msg::Show(y)) => x == y,
        _ => std::mem::discriminant(a) == std::mem::discriminant(b),
    }
}
