//! Tabs and window buttons on one line, for our own apps.
//!
//! Open the window with `decorations: false` so that the app draws its own
//! title bar, put [`strip`] at the top, and pass [`Event`]s that are about
//! the window to [`window_task`]. Dragging the empty part of the strip moves
//! the window; [`resize_edges`] gives the edges to resize it with.

use crate::{Ui, glyph};
use iced::{
    Alignment, Element, Length, Task, mouse,
    widget::{Space, container, mouse_area, row, stack, text},
    window,
};

#[derive(Debug, Clone, Copy)]
pub enum Event {
    Select(usize),
    CloseTab(usize),
    NewTab,
    /// The pointer went down on the empty part of the strip.
    Drag,
    ToggleMaximize,
    Minimize,
    CloseWindow,
    Resize(window::Direction),
}

/// Do what an [`Event`] about the window asks; `Task::none` for tab events.
pub fn window_task<T>(event: Event, id: window::Id) -> Task<T>
where
    T: Send + 'static,
{
    match event {
        Event::Drag => window::drag(id),
        Event::ToggleMaximize => window::toggle_maximize(id),
        Event::Minimize => window::minimize(id, true),
        Event::CloseWindow => window::close(id),
        Event::Resize(direction) => window::drag_resize(id, direction),
        Event::Select(_) | Event::CloseTab(_) | Event::NewTab => Task::none(),
    }
}

/// `titles` of the open tabs; `active` is shown raised.
pub fn strip<'a, M: Clone + 'a>(
    ui: Ui,
    titles: &[&'a str],
    active: usize,
    map: impl Fn(Event) -> M,
) -> Element<'a, M> {
    let mut bar = row![].spacing(2).align_y(Alignment::Center);
    for (i, title) in titles.iter().enumerate() {
        let close = ui
            .icon_button(
                glyph::line(glyph::CLOSE, 12.0, ui.mute()),
                Some(map(Event::CloseTab(i))),
                false,
                false,
            )
            .width(22)
            .height(22);
        let label = row![text(*title).size(13).color(ui.ink()), close]
            .spacing(8)
            .align_y(Alignment::Center);
        let tab = ui
            .tile_button(
                container(label).center_y(Length::Fill).padding([0, 10]),
                Some(map(Event::Select(i))),
                false,
                false,
            )
            .height(30);
        let tab: Element<'a, M> = if i == active {
            ui.well(tab, 8.0).into()
        } else {
            tab.into()
        };
        bar = bar.push(tab);
    }
    bar = bar.push(ui.icon_button(
        glyph::line(glyph::PLUS, 16.0, ui.ink()),
        Some(map(Event::NewTab)),
        false,
        false,
    ));
    let drag = mouse_area(Space::new().width(Length::Fill).height(Length::Fill))
        .on_press(map(Event::Drag))
        .on_double_click(map(Event::ToggleMaximize));
    bar = bar.push(drag);
    for (path, event) in [
        (glyph::MINIMIZE, Event::Minimize),
        (glyph::MAXIMIZE, Event::ToggleMaximize),
        (glyph::CLOSE, Event::CloseWindow),
    ] {
        bar = bar.push(ui.icon_button(
            glyph::line(path, 18.0, ui.ink()),
            Some(map(event)),
            false,
            false,
        ));
    }
    container(bar.padding([0, 6]).height(40))
        .width(Length::Fill)
        .style(move |_| container::Style {
            background: Some(ui.surface().into()),
            ..container::Style::default()
        })
        .into()
}

/// `content` with thin handles along the sides and bottom.
pub fn resize_edges<'a, M: Clone + 'a>(
    content: impl Into<Element<'a, M>>,
    map: impl Fn(Event) -> M,
) -> Element<'a, M> {
    use window::Direction::*;
    let handle = |w: Length, h: Length, direction, cursor| {
        mouse_area(Space::new().width(w).height(h))
            .interaction(cursor)
            .on_press(map(Event::Resize(direction)))
    };
    let side = |d| {
        handle(
            6.into(),
            Length::Fill,
            d,
            mouse::Interaction::ResizingHorizontally,
        )
    };
    let bottom = row![
        handle(
            16.into(),
            6.into(),
            SouthWest,
            mouse::Interaction::ResizingDiagonallyUp
        ),
        handle(
            Length::Fill,
            6.into(),
            South,
            mouse::Interaction::ResizingVertically
        ),
        handle(
            16.into(),
            6.into(),
            SouthEast,
            mouse::Interaction::ResizingDiagonallyDown
        ),
    ];
    let edges = iced::widget::column![
        row![side(West), Space::new().width(Length::Fill), side(East)].height(Length::Fill),
        bottom,
    ];
    stack![content.into(), edges].into()
}
