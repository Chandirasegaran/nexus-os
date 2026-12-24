//! Side panels: Up next (drag-reorderable queue) and Sound (10-band EQ, speed, sleep).

use super::{
    PANEL_W, QUEUE_ROW_H, S4, S8, S12, S16, T_BODY, T_SMALL, ellipsize, empty_state, shaping,
};
use crate::app::{Msg, MusicApp, Screen, SidePanel};
use iced::advanced::widget::{Tree, tree};
use iced::advanced::{Clipboard, Layout, Shell, Widget, layout, overlay, renderer};
use iced::widget::{Space, column, container, row, text};
use iced::{Alignment, Background, Border, Element, Event, Length, Point, Rectangle, Size, Vector, mouse};
use nexus_music::player::{BANDS, PRESETS};
use nexus_music::model;
use nexus_ui::{Kind, Ui, bold, glyph, mono, ui_font};
use std::path::Path;

const GRIP: &str = "M7 8h10M7 12h10M7 16h10";
const UP: &str = "M7 14l5-5 5 5";

pub fn side_panel<'a>(
    app: &'a MusicApp,
    ui: Ui,
    side: SidePanel,
    width: Length,
) -> Element<'a, Msg> {
    let title = match side {
        SidePanel::Queue => "Up next",
        SidePanel::Sound => "Sound",
    };
    let mut head = row![ui.heading(title).width(Length::Fill)]
        .spacing(S8)
        .align_y(Alignment::Center);
    if side == SidePanel::Queue && !app.now.queue.items.is_empty() {
        head = head.push(ui.button("Clear", Kind::Plain, Some(Msg::QueueClear), false));
    }
    head = head.push(ui.icon_button(
        glyph::line(glyph::CLOSE, 16.0, ui.ink()),
        Some(Msg::ToggleSide(side)),
        false,
        false,
    ));
    let body = match side {
        SidePanel::Queue => queue_body(app, ui),
        SidePanel::Sound => sound_body(app, ui),
    };
    container(column![head, ui.rule(), body].spacing(S12))
        .padding(S12)
        .width(width)
        .height(Length::Fill)
        .into()
}

fn queue_body<'a>(app: &'a MusicApp, ui: Ui) -> Element<'a, Msg> {
    let items = &app.now.queue.items;
    if items.is_empty() {
        return empty_state(
            ui,
            "Nothing up next.",
            "Browse songs",
            Msg::Screen(Screen::Library),
        );
    }
    let mut list = column![];
    for (i, item) in items.iter().enumerate() {
        let current = i == app.now.queue.at;
        let (title, artist) = match app.lib.get(&item.path) {
            Some(t) => (t.title.clone(), t.artist_name().to_owned()),
            None => (
                Path::new(&item.path)
                    .file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                String::new(),
            ),
        };
        let room = (PANEL_W - 130.0).max(80.0);
        let title = ellipsize(&title, T_BODY, if current { bold() } else { ui_font() }, room);
        let artist = ellipsize(&artist, T_SMALL, ui_font(), room);
        let line = row![
            glyph::line(GRIP, 16.0, ui.mute()),
            column![
                text(title.clone())
                    .size(T_BODY)
                    .font(if current { bold() } else { ui_font() })
                    .color(if current { ui.accent() } else { ui.ink() })
                    .shaping(shaping(&title))
                    .wrapping(text::Wrapping::None),
                text(artist.clone())
                    .size(T_SMALL)
                    .color(ui.mute())
                    .shaping(shaping(&artist))
                    .wrapping(text::Wrapping::None),
            ]
            .spacing(2)
            .width(Length::Fill),
            ui.icon_button(
                glyph::line(UP, 16.0, ui.mute()),
                (i > 0).then_some(Msg::QueueShift(i, i - 1)),
                false,
                false,
            )
            .width(28)
            .height(28),
            ui.icon_button(
                glyph::line(glyph::CLOSE, 14.0, ui.mute()),
                Some(Msg::QueueRemove(i)),
                false,
                false,
            )
            .width(28)
            .height(28),
        ]
        .spacing(S4)
        .align_y(Alignment::Center);
        list = list.push(
            container(line)
                .padding([0.0, S4])
                .height(QUEUE_ROW_H)
                .width(Length::Fill)
                .align_y(Alignment::Center),
        );
    }
    let draggable = Element::new(QueueDrag {
        content: list.into(),
        count: items.len(),
        accent: ui.accent(),
        hover: ui.hover(),
    });
    ui.scroll(draggable).height(Length::Fill).into()
}

fn sound_body<'a>(app: &'a MusicApp, ui: Ui) -> Element<'a, Msg> {
    let active_preset = model::preset_index(&app.now.eq);
    let mut presets = row![].spacing(S4);
    for (i, (name, _)) in PRESETS.iter().take(3).enumerate() {
        presets = presets.push(ui.button(
            *name,
            if active_preset == Some(i) {
                Kind::Solid
            } else {
                Kind::Plain
            },
            Some(Msg::Preset(i)),
            false,
        ));
    }
    let mut presets2 = row![].spacing(S4);
    for (i, (name, _)) in PRESETS.iter().enumerate().skip(3) {
        presets2 = presets2.push(ui.button(
            *name,
            if active_preset == Some(i) {
                Kind::Solid
            } else {
                Kind::Plain
            },
            Some(Msg::Preset(i)),
            false,
        ));
    }
    let mut eq_col = column![presets, presets2].spacing(S4);
    for (i, freq) in BANDS.iter().enumerate() {
        let gain = app.now.eq[i];
        let val = (gain.round() as i32 + 12).clamp(0, 24) as u32;
        let shown = if gain >= 0.5 {
            format!("+{:.0}", gain)
        } else {
            format!("{:.0}", gain)
        };
        eq_col = eq_col.push(
            row![
                container(text(*freq).size(T_SMALL).font(mono()).color(ui.mute())).width(36),
                ui.slider(0..=24, val, move |v| Msg::Band(i, v as f32 - 12.0))
                    .width(Length::Fill),
                container(text(shown).size(T_SMALL).font(mono()).color(ui.mute()))
                    .width(28)
                    .align_x(Alignment::End),
            ]
            .spacing(S8)
            .align_y(Alignment::Center),
        );
    }

    let speed_pct = (app.now.speed * 100.0).round().clamp(50.0, 200.0) as u32;
    let speed_row = column![
        row![
            ui.text("Speed").size(T_BODY).width(Length::Fill),
            text(format!("{:.2}×", app.now.speed))
                .size(T_SMALL)
                .font(mono())
                .color(ui.mute()),
        ]
        .align_y(Alignment::Center),
        ui.slider(50..=200, speed_pct, |v| Msg::Speed(f64::from(v) / 100.0))
            .width(Length::Fill),
    ]
    .spacing(S4);

    let level_row = row![
        ui.text("Level loudness").size(T_BODY).width(Length::Fill),
        ui.toggle(app.now.level, Some(Msg::Level(!app.now.level)), false),
    ]
    .align_y(Alignment::Center);

    let mut sleep_row = row![].spacing(S4);
    for mins in [0u32, 15, 30, 60] {
        let label = if mins == 0 {
            "Never".to_owned()
        } else {
            format!("{mins} m")
        };
        sleep_row = sleep_row.push(ui.button(
            label,
            if app.now.sleep == mins {
                Kind::Solid
            } else {
                Kind::Plain
            },
            Some(Msg::Sleep(mins)),
            false,
        ));
    }

    let content = column![
        eq_col,
        ui.rule(),
        speed_row,
        level_row,
        ui.rule(),
        column![ui.text("Stop playing after").size(T_BODY), sleep_row].spacing(S8),
    ]
    .spacing(S12);
    ui.scroll(content).height(Length::Fill).into()
}

#[derive(Default)]
struct DragState {
    dragging: Option<(usize, usize, Point)>,
    hovered: Option<usize>,
}

struct QueueDrag<'a> {
    content: Element<'a, Msg>,
    count: usize,
    accent: iced::Color,
    hover: iced::Color,
}

impl Widget<Msg, iced::Theme, iced::Renderer> for QueueDrag<'_> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<DragState>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(DragState::default())
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.content
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits)
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &iced::Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Msg>,
        viewport: &Rectangle,
    ) {
        let s = tree.state.downcast_mut::<DragState>();
        let bounds = layout.bounds();
        let row_at = |p: Point| -> usize {
            ((p.y - bounds.y).max(0.0) / QUEUE_ROW_H).floor() as usize
        };
        match event {
            Event::Mouse(mouse::Event::CursorMoved { position }) => {
                s.hovered = bounds
                    .contains(*position)
                    .then(|| row_at(*position).min(self.count.saturating_sub(1)));
                if let Some((from, _, origin)) = s.dragging {
                    let over = row_at(*position).min(self.count.saturating_sub(1));
                    s.dragging = Some((from, over, origin));
                }
            }
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                if let Some(pos) = cursor.position_over(bounds)
                    && self.count > 0
                    && pos.x < bounds.x + bounds.width - 68.0
                {
                    let idx = row_at(pos).min(self.count - 1);
                    s.dragging = Some((idx, idx, pos));
                }
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                if let Some((from, to, origin)) = s.dragging.take() {
                    let moved = cursor
                        .position()
                        .is_some_and(|p| (p.y - origin.y).abs() > 8.0);
                    if moved && from != to {
                        shell.publish(Msg::QueueShift(from, to));
                    } else if !moved {
                        shell.publish(Msg::QueueJump(from));
                    }
                }
            }
            _ => {}
        }
        self.content.as_widget_mut().update(
            &mut tree.children[0],
            event,
            layout,
            cursor,
            renderer,
            clipboard,
            shell,
            viewport,
        );
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        let s = tree.state.downcast_ref::<DragState>();
        if s.dragging.is_some() {
            return mouse::Interaction::Grabbing;
        }
        self.content.as_widget().mouse_interaction(
            &tree.children[0],
            layout,
            cursor,
            viewport,
            renderer,
        )
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut iced::Renderer,
        theme: &iced::Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        use iced::advanced::Renderer as _;
        let s = tree.state.downcast_ref::<DragState>();
        let bounds = layout.bounds();
        if let Some(h) = s.hovered {
            let rect = Rectangle {
                x: bounds.x,
                y: bounds.y + h as f32 * QUEUE_ROW_H,
                width: bounds.width,
                height: QUEUE_ROW_H,
            };
            renderer.fill_quad(
                renderer::Quad {
                    bounds: rect,
                    border: Border {
                        radius: 8.0.into(),
                        ..Border::default()
                    },
                    ..renderer::Quad::default()
                },
                Background::Color(self.hover),
            );
        }
        self.content.as_widget().draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            layout,
            cursor,
            viewport,
        );
        if let Some((from, to, _)) = s.dragging
            && from != to
        {
            let y = bounds.y + to as f32 * QUEUE_ROW_H;
            renderer.fill_quad(
                renderer::Quad {
                    bounds: Rectangle {
                        x: bounds.x,
                        y,
                        width: bounds.width,
                        height: 2.0,
                    },
                    ..renderer::Quad::default()
                },
                Background::Color(self.accent),
            );
        }
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &iced::Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Msg, iced::Theme, iced::Renderer>> {
        self.content.as_widget_mut().overlay(
            &mut tree.children[0],
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}
