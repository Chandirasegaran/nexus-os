//! The programs behind the task bar's "More" arrow, when they do not fit.
//! Each row does what its button in the bar does: click, right click for
//! its menu, middle click for another window, and the keyboard walks them.

use super::{Panel, Place, Press, Room};
use crate::{
    app::{Data, Message},
    bar,
    effect::Effect,
};
use iced::{
    Alignment, Element, Length,
    keyboard::key::Named,
    widget::{Space, column, container, mouse_area, row, text},
};
use nexus_ui::{
    Ui,
    nav::{Act as Nav, Ring},
};

const WIDTH: f32 = 280.0;
const LINE: f32 = 44.0;

pub struct More {
    /// Left edge of the arrow in the bar, so the list opens over it.
    x: f32,
    /// The programs behind the arrow when it was opened, by app id.
    ids: Vec<String>,
    ring: Ring,
}

impl More {
    pub fn new(x: f32, ids: Vec<String>) -> Self {
        Self {
            x,
            ids,
            ring: Ring::first(),
        }
    }

    /// The tasks behind the arrow that are still there, in bar order.
    fn behind<'a>(&self, tasks: &'a [crate::apps::Task]) -> Vec<&'a crate::apps::Task> {
        self.ids
            .iter()
            .filter_map(|id| tasks.iter().find(|t| &t.id == id))
            .collect()
    }
}

impl Panel for More {
    fn view<'a>(&'a self, data: &'a Data, ui: Ui, room: Room) -> Element<'a, Message> {
        let tasks = data.tasks();
        let behind = self.behind(&tasks);
        let mut list = column![].padding(8);
        for (row_at, task) in behind.iter().enumerate() {
            let open = !task.windows.is_empty();
            // The same mark as in the bar: a line under a program that is
            // open, longer and in the accent colour for the one in front.
            let mark: Element<'a, Message> = if open {
                let (w, fill) = if task.focused() {
                    (20.0, ui.accent())
                } else {
                    (6.0, ui.ink().scale_alpha(0.7))
                };
                container(Space::new().width(w).height(3.0))
                    .style(move |_| container::Style {
                        background: Some(fill.into()),
                        border: iced::border::rounded(1.5),
                        ..container::Style::default()
                    })
                    .into()
            } else {
                Space::new().width(6.0).height(3.0).into()
            };
            let name = container(
                text(task.name.clone())
                    .size(14)
                    .wrapping(text::Wrapping::None),
            )
            .width(Length::Fill)
            .clip(true);
            let line = row![
                data.icons.get(&task.id).view(24.0, ui.alpha),
                name,
                mark,
            ]
            .spacing(12)
            .align_y(Alignment::Center);
            let menu = bar::task_menu(data, task, self.x);
            list = list.push(
                mouse_area(
                    ui.row_button(
                        line,
                        Some(Message::Do(Effect::Chain(vec![
                            Effect::Close,
                            Effect::Task(task.id.clone()),
                        ]))),
                        false,
                        self.ring.is(row_at),
                    )
                    .height(LINE),
                )
                .on_right_release(Message::Do(Effect::Open(menu)))
                .on_middle_release(Message::Do(Effect::Chain(vec![
                    Effect::Close,
                    Effect::TaskNew(task.id.clone()),
                ]))),
            );
        }
        if behind.is_empty() {
            list = list.push(
                container(text("Everything fits in the task bar").size(14)).padding(8),
            );
        }
        let high = (behind.len().max(1) as f32 * LINE + 16.0).min((room.height - 16.0).max(LINE));
        ui.panel(ui.scroll(list), 12.0)
            .width(WIDTH.min((room.width - 16.0).max(160.0)))
            .height(high)
            .into()
    }

    fn place(&self, _: &Data, room: Room) -> Place {
        let x = (self.x + 24.0 - WIDTH / 2.0)
            .clamp(8.0, (room.width - WIDTH - 8.0).max(8.0));
        Place::bottom(Alignment::Start, x)
    }

    fn key(&mut self, press: &Press, data: &Data) -> Vec<Effect> {
        let tasks = data.tasks();
        let behind = self.behind(&tasks);
        if press.is(Named::ContextMenu) {
            return self
                .ring
                .at
                .and_then(|row| behind.get(row))
                .map(|task| Effect::Open(bar::task_menu(data, task, self.x)))
                .into_iter()
                .collect();
        }
        match self.ring.key(&press.key, press.modifiers, behind.len(), 1) {
            Nav::Activate(row) => behind.get(row).map_or_else(Vec::new, |task| {
                vec![Effect::Close, Effect::Task(task.id.clone())]
            }),
            _ => Vec::new(),
        }
    }
}
