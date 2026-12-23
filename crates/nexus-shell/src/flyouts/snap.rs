//! Snap layouts (Win+Z): pick a place for the window you were using.

use super::{Panel, Place, Press, Room};
use crate::{
    app::{Data, Message},
    effect::Effect,
};
use iced::{
    Alignment, Element, Length,
    keyboard::key::Named,
    widget::{Space, column, container, row},
};
use nexus_ipc::{Rect, Request};
use nexus_ui::{Ui, nav::Ring};

/// Between windows and to the screen's edges, as the window manager snaps.
const GAP: i32 = 8;
/// Left, top, width and height in twelfths of the screen.
type Zone = (i32, i32, i32, i32);
/// Left edge, width and the heights (with their zone numbers) of one column.
type Column = (i32, i32, Vec<(i32, usize)>);
const LAYOUTS: [&[Zone]; 6] = [
    &[(0, 0, 6, 12), (6, 0, 6, 12)],
    &[(0, 0, 8, 12), (8, 0, 4, 12)],
    &[(0, 0, 4, 12), (4, 0, 4, 12), (8, 0, 4, 12)],
    &[(0, 0, 6, 12), (6, 0, 6, 6), (6, 6, 6, 6)],
    &[(0, 0, 6, 6), (6, 0, 6, 6), (0, 6, 6, 6), (6, 6, 6, 6)],
    &[(0, 0, 3, 12), (3, 0, 6, 12), (9, 0, 3, 12)],
];

/// The window rectangle of a zone in `area`.
pub fn zone_rect(area: Rect, zone: Zone) -> Rect {
    let (x, y, w, h) = zone;
    let edge = |from: i32, size: i32, at: i32| from + (size - GAP) * at / 12;
    let left = edge(area.x, area.w, x) + GAP;
    let top = edge(area.y, area.h, y) + GAP;
    Rect {
        x: left,
        y: top,
        w: edge(area.x, area.w, x + w) - left,
        h: edge(area.y, area.h, y + h) - top,
    }
}

#[derive(Default)]
pub struct Layouts {
    ring: Ring,
}

fn zones() -> impl Iterator<Item = Zone> {
    LAYOUTS.iter().flat_map(|l| l.iter().copied())
}

fn place_window(data: &Data, zone: Zone) -> Option<Effect> {
    let id = data.last_focused?;
    let window = data.windows.iter().find(|w| w.id == id)?;
    let output = data.outputs.iter().find(|o| o.name == window.output)?;
    Some(Effect::Chain(vec![
        Effect::Close,
        Effect::Ipc(Request::Move {
            id,
            rect: zone_rect(output.work_area, zone),
        }),
        Effect::Ipc(Request::Focus { id }),
    ]))
}

impl Panel for Layouts {
    fn view<'a>(&'a self, data: &'a Data, ui: Ui, _: Room) -> Element<'a, Message> {
        let title = data
            .last_focused
            .and_then(|id| data.windows.iter().find(|w| w.id == id))
            .map(|w| data.apps.name_of(&w.app_id));
        let mut content = column![ui.heading(match &title {
            Some(t) => format!("Place {t}"),
            None => "Open a window first".into(),
        })]
        .spacing(10);
        let mut i = 0;
        for line in LAYOUTS.chunks(3) {
            let mut cards = row![].spacing(10);
            for layout in line {
                const W: f32 = 108.0;
                const H: f32 = 72.0;
                // Twelfths drawn as columns of blocks.
                let mut columns: Vec<Column> = Vec::new();
                for (x, _, w, h) in layout.iter().copied() {
                    match columns.iter_mut().find(|c| c.0 == x) {
                        Some(c) => c.2.push((h, i)),
                        None => columns.push((x, w, vec![(h, i)])),
                    }
                    i += 1;
                }
                let mut card = row![].spacing(4);
                for (_, w, blocks) in columns {
                    let mut stack = column![].spacing(4);
                    for (h, n) in blocks {
                        let zone = zones().nth(n).unwrap_or((0, 0, 12, 12));
                        let selected = self.ring.is(n);
                        let fill = if selected { ui.accent() } else { ui.line() };
                        let block = container(
                            Space::new().width(Length::Fill).height(Length::Fill),
                        )
                        .style(move |_| container::Style {
                            background: Some(fill.into()),
                            border: iced::border::rounded(4),
                            ..container::Style::default()
                        });
                        stack = stack.push(
                            ui.tile_button(
                                block,
                                place_window(data, zone).map(Message::Do),
                                false,
                                selected,
                            )
                            .padding(0)
                            .width(W * w as f32 / 12.0 - 3.0)
                            .height(H * h as f32 / 12.0 - 2.0),
                        );
                    }
                    card = card.push(stack);
                }
                cards = cards.push(ui.well(card.padding(6), 10.0));
            }
            content = content.push(cards);
        }
        ui.panel(content.padding(16), 16.0).into()
    }

    fn place(&self, _: &Data, _: Room) -> Place {
        Place {
            x: Alignment::Center,
            y: Alignment::Start,
            margin: (0.0, 12.0),
        }
    }

    fn key(&mut self, press: &Press, data: &Data) -> Vec<Effect> {
        let len = zones().count();
        let chosen = if press.is(Named::Enter) || press.is(Named::Space) {
            self.ring.at
        } else {
            self.ring.key(&press.key, press.modifiers, len, 1);
            None
        };
        chosen
            .and_then(|i| zones().nth(i))
            .and_then(|z| place_window(data, z))
            .map(|e| vec![e])
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn halves_share_the_gap() {
        let area = Rect {
            x: 0,
            y: 40,
            w: 1280,
            h: 700,
        };
        let left = zone_rect(area, (0, 0, 6, 12));
        let right = zone_rect(area, (6, 0, 6, 12));
        assert_eq!(left.x, 8);
        assert_eq!(right.x - (left.x + left.w), GAP);
        assert_eq!(right.x + right.w, 1272);
        assert_eq!((left.y, left.h), (48, 684));
    }
}
