//! Function grapher page: equations, interactive canvas plot, zoom and pan.

use crate::app::{Calculator, Msg};
use iced::{
    Alignment, Color, Element, Event, Length, Padding, Point, Rectangle, Renderer, Size, Theme,
    Vector,
    advanced::{
        Clipboard, Layout, Shell, Widget, layout, mouse, overlay, renderer,
        widget::{Operation, Tree, tree},
    },
    widget::{
        Space, canvas::{self, Canvas, Frame, Path, Stroke}, column, container, row, stack, text,
    },
};
use nexus_app::{Kind, Ui};
use nexus_calc::graph::{self, Equation, GraphState, Viewport};
use nexus_ui::glyph;
use shell_core::calc::Angle;

pub fn view<'a>(app: &'a Calculator, ui: Ui) -> Element<'a, Msg> {
    let g = &app.calc.graph;
    let controls = top_bar(g, ui);
    let equations = equation_list(g, ui);
    let plot_box = plot_area(g, ui);
    column![controls, equations, plot_box]
        .spacing(8)
        .padding(Padding {
            top: 4.0,
            right: 16.0,
            bottom: 16.0,
            left: 16.0,
        })
        .height(Length::Fill)
        .into()
}

fn curve_color(ui: Ui, index: usize) -> Color {
    let st = ui.states();
    match index % 4 {
        0 => ui.accent(),
        1 => st.performance,
        2 => st.charge,
        _ => st.low,
    }
}

fn top_bar<'a>(g: &GraphState, ui: Ui) -> Element<'a, Msg> {
    let angle = match g.angle {
        Angle::Radians => "RAD",
        Angle::Degrees => "DEG",
    };
    let tool = |label: &'static str, msg: Option<Msg>| {
        let face = container(text(label).size(13).color(ui.ink()))
            .center_y(Length::Fill)
            .padding([0, 12]);
        ui.well(ui.tile_button(face, msg, false, false).height(32), 8.0)
    };
    let can_add = g.equations.len() < graph::MAX_EQS;
    row![
        tool(angle, Some(Msg::GraphAngle)),
        tool("Add", can_add.then_some(Msg::GraphAdd)),
        Space::new().width(Length::Fill),
        tool("−", Some(Msg::GraphZoom(1.333, 0.5, 0.5))),
        tool("+", Some(Msg::GraphZoom(0.75, 0.5, 0.5))),
        tool("Reset", Some(Msg::GraphReset)),
    ]
    .spacing(8)
    .align_y(Alignment::Center)
    .into()
}

fn equation_list<'a>(g: &GraphState, ui: Ui) -> Element<'a, Msg> {
    let mut list = column![].spacing(4);
    for (i, eq) in g.equations.iter().enumerate() {
        let color = curve_color(ui, i);
        let swatch = container(Space::new().width(12).height(12)).style(move |_| container::Style {
            background: Some(color.into()),
            border: iced::Border {
                radius: 6.0.into(),
                ..iced::Border::default()
            },
            ..container::Style::default()
        });
        let field = ui
            .text_field("y = sin(x)", &eq.text)
            .on_input(move |t| Msg::GraphEq(i, t));
        let can_clear = g.equations.len() > 1 || !eq.text.is_empty();
        let remove = ui.icon_button(
            glyph::line(glyph::CLOSE, 14.0, ui.mute()),
            can_clear.then_some(Msg::GraphRemove(i)),
            false,
            false,
        );
        let mut line = row![
            swatch,
            text(format!("y{} =", i + 1)).size(13).color(ui.mute()),
            field,
            remove,
        ]
        .spacing(8)
        .align_y(iced::Alignment::Center);
        if !eq.text.trim().is_empty()
            && let Err(err) = &eq.expr
        {
            line = line.push(text(err.to_string()).size(12).color(ui.states().low));
        }
        list = list.push(line);
    }
    list.into()
}

fn plot_area<'a>(g: &GraphState, ui: Ui) -> Element<'a, Msg> {
    let has_curve = g.equations.iter().any(|e| e.expr.is_ok());
    let canvas_el: Element<'a, Msg> = Canvas::new(PlotProgram {
        equations: g.equations.clone(),
        viewport: g.viewport,
        angle: g.angle,
        ui,
    })
    .width(Length::Fill)
    .height(Length::Fill)
    .into();
    let plot = ui.well(
        // The wheel zooms here, notch by notch.
        container(nexus_ui::raw_wheel(Element::new(PlotBox { inner: canvas_el })))
            .width(Length::Fill)
            .height(Length::Fill)
            .clip(true),
        12.0,
    );
    if has_curve {
        return plot.into();
    }
    let empty = ui.panel(
        container(
            column![
                ui.text("Type an equation such as sin(x) or x^2 - 2").size(14),
                ui.button(
                    "Plot sin(x)",
                    Kind::Solid,
                    Some(Msg::GraphExample("sin(x)")),
                    false,
                ),
            ]
            .spacing(12)
            .align_x(iced::Alignment::Center),
        )
        .padding(16),
        12.0,
    );
    stack![plot, container(empty).center(Length::Fill).padding(16)].into()
}

struct PlotProgram {
    equations: Vec<Equation>,
    viewport: Viewport,
    angle: Angle,
    ui: Ui,
}

impl PlotProgram {
    fn to_px(&self, x: f64, y: f64, size: Size) -> Point {
        let px = ((x - self.viewport.x_min) / (self.viewport.x_max - self.viewport.x_min)) as f32
            * size.width;
        let py = ((self.viewport.y_max - y) / (self.viewport.y_max - self.viewport.y_min)) as f32
            * size.height;
        Point::new(px, py)
    }

    fn draw_grid(&self, frame: &mut Frame, size: Size) {
        let grid = Stroke::default().with_width(1.0).with_color(self.ui.line());
        let axis = Stroke::default().with_width(1.5).with_color(self.ui.mute());
        for (vx, label) in graph::ticks(self.viewport.x_min, self.viewport.x_max, 6) {
            let p = self.to_px(vx, 0.0, size);
            let s = if vx.abs() < 1e-12 { axis } else { grid };
            frame.stroke(&Path::line(Point::new(p.x, 0.0), Point::new(p.x, size.height)), s);
            let ly = if self.viewport.y_min <= 0.0 && self.viewport.y_max >= 0.0 {
                (p.y + 4.0).clamp(4.0, (size.height - 16.0).max(4.0))
            } else {
                (size.height - 16.0).max(4.0)
            };
            // A number that would be cut by the right edge is left out.
            if p.x > size.width - 24.0 {
                continue;
            }
            frame.fill_text(canvas::Text {
                content: label,
                position: Point::new(p.x + 4.0, ly),
                color: self.ui.mute(),
                size: iced::Pixels(11.0),
                font: nexus_ui::ui_font(),
                ..canvas::Text::default()
            });
        }
        for (vy, label) in graph::ticks(self.viewport.y_min, self.viewport.y_max, 5) {
            let p = self.to_px(0.0, vy, size);
            let s = if vy.abs() < 1e-12 { axis } else { grid };
            frame.stroke(&Path::line(Point::new(0.0, p.y), Point::new(size.width, p.y)), s);
            if vy.abs() >= 1e-12 && p.y > 16.0 && p.y < size.height - 8.0 {
                let lx = if self.viewport.x_min <= 0.0 && self.viewport.x_max >= 0.0 {
                    (p.x + 4.0).clamp(4.0, (size.width - 44.0).max(4.0))
                } else {
                    4.0
                };
                frame.fill_text(canvas::Text {
                    content: label,
                    position: Point::new(lx, p.y - 14.0),
                    color: self.ui.mute(),
                    size: iced::Pixels(11.0),
                    font: nexus_ui::ui_font(),
                    ..canvas::Text::default()
                });
            }
        }
    }

    fn draw_curves(&self, frame: &mut Frame, size: Size) {
        let steps = (size.width as usize).clamp(120, 600);
        for (i, eq) in self.equations.iter().enumerate() {
            let Ok(expr) = &eq.expr else { continue };
            let stroke = Stroke::default()
                .with_width(2.2)
                .with_color(curve_color(self.ui, i))
                .with_line_cap(canvas::LineCap::Round);
            for seg in graph::sample_curve(expr, &self.viewport, steps, self.angle) {
                let path = Path::new(|b| {
                    for (j, (x, y)) in seg.iter().enumerate() {
                        let p = self.to_px(*x, *y, size);
                        let clamped = Point::new(p.x, p.y.clamp(-size.height, size.height * 2.0));
                        if j == 0 {
                            b.move_to(clamped);
                        } else {
                            b.line_to(clamped);
                        }
                    }
                });
                frame.stroke(&path, stroke);
            }
        }
    }

    fn draw_trace(&self, frame: &mut Frame, size: Size, pos: Point) {
        let fx = (pos.x / size.width.max(1.0)) as f64;
        let x = self.viewport.x_min + (self.viewport.x_max - self.viewport.x_min) * fx;
        let Some((i, expr)) = self
            .equations
            .iter()
            .enumerate()
            .find_map(|(i, e)| e.expr.as_ref().ok().map(|ex| (i, ex)))
        else {
            return;
        };
        let Some(y) = expr.eval(x, self.angle) else {
            return;
        };
        let pt = self.to_px(x, y, size);
        if pt.y >= 0.0 && pt.y <= size.height {
            frame.fill(&Path::circle(pt, 4.5), curve_color(self.ui, i));
        }
        let label = format!("({}, {})", graph::format_num(x), graph::format_num(y));
        frame.fill_text(canvas::Text {
            content: label,
            position: Point::new((size.width - 140.0).max(8.0), 8.0),
            color: self.ui.ink(),
            size: iced::Pixels(12.0),
            font: nexus_ui::mono(),
            ..canvas::Text::default()
        });
    }
}

impl<M> canvas::Program<M> for PlotProgram {
    type State = ();

    fn draw(
        &self,
        _: &(),
        renderer: &Renderer,
        _: &Theme,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        self.draw_grid(&mut frame, bounds.size());
        self.draw_curves(&mut frame, bounds.size());
        if let Some(pos) = cursor.position_in(bounds) {
            self.draw_trace(&mut frame, bounds.size(), pos);
        }
        vec![frame.into_geometry()]
    }
}

struct PlotBox<'a> {
    inner: Element<'a, Msg>,
}

#[derive(Default)]
struct DragState {
    dragging: Option<Point>,
}

impl Widget<Msg, iced::Theme, iced::Renderer> for PlotBox<'_> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<DragState>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(DragState::default())
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.inner)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.inner));
    }

    fn size(&self) -> Size<Length> {
        self.inner.as_widget().size()
    }

    fn size_hint(&self) -> Size<Length> {
        self.inner.as_widget().size_hint()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let node = self.inner.as_widget_mut().layout(&mut tree.children[0], renderer, limits);
        layout::Node::with_children(node.size(), vec![node])
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn Operation,
    ) {
        if let Some(child) = layout.children().next() {
            self.inner.as_widget_mut().operate(&mut tree.children[0], child, renderer, operation);
        }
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
        let over = cursor.position_over(bounds);
        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) if over.is_some() => {
                s.dragging = over;
                shell.capture_event();
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                s.dragging = None;
            }
            Event::Mouse(mouse::Event::CursorMoved { position }) => {
                if let Some(prev) = s.dragging {
                    let d = *position - prev;
                    s.dragging = Some(*position);
                    let dx = -(d.x as f64) / f64::from(bounds.width.max(1.0));
                    let dy = (d.y as f64) / f64::from(bounds.height.max(1.0));
                    shell.publish(Msg::GraphPan(dx, dy));
                }
            }
            Event::Mouse(mouse::Event::WheelScrolled { delta }) => {
                if let Some(at) = over {
                    let lines = match *delta {
                        mouse::ScrollDelta::Lines { y, .. } => y,
                        mouse::ScrollDelta::Pixels { y, .. } => y / 24.0,
                    };
                    let factor = if lines > 0.0 { 0.85 } else { 1.18 };
                    let fx = ((at.x - bounds.x) / bounds.width.max(1.0)) as f64;
                    let fy = (1.0 - (at.y - bounds.y) / bounds.height.max(1.0)) as f64;
                    shell.publish(Msg::GraphZoom(factor, fx, fy));
                    shell.capture_event();
                }
            }
            _ => {}
        }
        if let Some(child) = layout.children().next() {
            self.inner.as_widget_mut().update(
                &mut tree.children[0],
                event,
                child,
                cursor,
                renderer,
                clipboard,
                shell,
                viewport,
            );
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _: &Rectangle,
        _: &iced::Renderer,
    ) -> mouse::Interaction {
        let s = tree.state.downcast_ref::<DragState>();
        if s.dragging.is_some() {
            mouse::Interaction::Grabbing
        } else if cursor.position_over(layout.bounds()).is_some() {
            mouse::Interaction::Crosshair
        } else {
            mouse::Interaction::None
        }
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
        if let Some(child) = layout.children().next() {
            self.inner.as_widget().draw(
                &tree.children[0],
                renderer,
                theme,
                style,
                child,
                cursor,
                viewport,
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
        let child = layout.children().next()?;
        self.inner
            .as_widget_mut()
            .overlay(&mut tree.children[0], child, renderer, viewport, translation)
    }
}
