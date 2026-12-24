//! Top-level page routing, status bar, and text fitting with ellipsis.

use crate::app::{Archives, Msg};
use crate::model::{self, Page};
use crate::queue::JobStatus;
use iced::advanced::text::{self as adv_text, Paragraph as _};
use iced::widget::{Space, column, container, row};
use iced::{Alignment, Border, Element, Font, Length, Pixels};
use nexus_app::{Cx, Kind, Ui};

/// Measure single-line text width with Advanced shaping (supports Tamil and emoji).
fn measure_line(words: &str, size: f32, font: Font) -> f32 {
    type Shaped = <iced::Renderer as adv_text::Renderer>::Paragraph;
    Shaped::with_text(adv_text::Text {
        content: words,
        bounds: iced::Size::INFINITE,
        size: Pixels(size),
        line_height: adv_text::LineHeight::default(),
        font,
        align_x: adv_text::Alignment::Default,
        align_y: iced::alignment::Vertical::Top,
        shaping: adv_text::Shaping::Advanced,
        wrapping: adv_text::Wrapping::None,
    })
    .min_bounds()
    .width
}

/// Truncate `words` to fit within `room` pixels, appending an ellipsis if cut.
pub fn ellipsize(words: &str, size: f32, font: Font, room: f32) -> String {
    if room <= 16.0 || measure_line(words, size, font) <= room {
        return words.to_owned();
    }
    let mut cut = words.to_owned();
    while cut.pop().is_some() {
        let candidate = format!("{}…", cut.trim_end());
        if measure_line(&candidate, size, font) <= room {
            return candidate;
        }
    }
    "…".to_owned()
}

pub fn page<'a>(app: &'a Archives, cx: &'a Cx<Msg>) -> Element<'a, Msg> {
    let ui = cx.ui;
    let body: Element<'a, Msg> = match app.page {
        Page::Browse => crate::view_browse::browse_page(app, cx),
        Page::Create => crate::view_create::create_page(app, cx),
        Page::Tools => crate::view_tools::tools_page(app, cx),
        Page::Queue => crate::view_queue::queue_page(app, cx),
    };
    let mut col = column![container(body).width(Length::Fill).height(Length::Fill)];
    if let Some(bar) = status_bar(app, ui, cx.size.width) {
        col = col.push(bar);
    }
    let root = container(col).width(Length::Fill).height(Length::Fill);
    if app.drag_over {
        let accent = ui.accent();
        root.style(move |_| container::Style {
            border: Border {
                color: accent,
                width: 2.0,
                radius: 8.0.into(),
            },
            ..container::Style::default()
        })
        .into()
    } else {
        root.into()
    }
}

fn status_bar<'a>(app: &'a Archives, ui: Ui, width: f32) -> Option<Element<'a, Msg>> {
    if let Some(active) = app.queue.active() {
        let p = &active.progress;
        let pct = if p.bytes > 0 && p.bytes_done <= p.bytes {
            format!("{}%", p.bytes_done * 100 / p.bytes)
        } else {
            model::size(p.bytes_done)
        };
        let state = if active.status == JobStatus::Paused {
            "Paused"
        } else {
            &pct
        };
        let label = ellipsize(
            &format!("{}: {state}", active.title),
            13.0,
            nexus_ui::ui_font(),
            (width - 240.0).max(120.0),
        );
        let pause_lbl = if active.status == JobStatus::Paused {
            "Resume"
        } else {
            "Pause"
        };
        let line = row![
            ui.text(label).size(13),
            Space::new().width(Length::Fill),
            ui.button(
                pause_lbl,
                Kind::Plain,
                Some(Msg::PauseJob(active.id)),
                false
            )
            .height(28),
            ui.button("Stop", Kind::Plain, Some(Msg::CancelJob(active.id)), false)
                .height(28),
            ui.button("Queue", Kind::Plain, Some(Msg::Page(Page::Queue)), false)
                .height(28),
        ]
        .spacing(8)
        .align_y(Alignment::Center);
        return Some(
            ui.well(line.padding([8, 16]), 0.0)
                .width(Length::Fill)
                .into(),
        );
    }
    // The queue lists what was done itself.
    if let Some((said, made)) = &app.done
        && app.page != Page::Queue
    {
        let label = ellipsize(said, 13.0, nexus_ui::ui_font(), (width - 140.0).max(120.0));
        let mut line = row![ui.text(label).size(13), Space::new().width(Length::Fill)]
            .spacing(8)
            .align_y(Alignment::Center);
        if let Some(p) = made {
            line = line.push(
                ui.button(
                    "Show",
                    Kind::Plain,
                    Some(Msg::ShowMade(Some(p.clone()))),
                    false,
                )
                .height(28),
            );
        }
        return Some(
            ui.well(line.padding([8, 16]), 0.0)
                .width(Length::Fill)
                .into(),
        );
    }
    None
}
