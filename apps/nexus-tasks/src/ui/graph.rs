//! A filled line over time, drawn with plain boxes.

use iced::advanced::widget::Tree;
use iced::advanced::{Layout, Renderer as _, Widget, layout, renderer};
use iced::{Background, Color, Element, Length, Point, Rectangle, Size, mouse};

pub struct Graph {
    /// Oldest first; a gap is not a number.
    pub values: Vec<f32>,
    /// How many readings the whole width holds.
    pub span: usize,
    pub top: f32,
    pub color: Color,
    pub grid: Color,
    pub back: Color,
    pub width: Length,
    pub height: f32,
    pub lines: bool,
}

impl<M> Widget<M, iced::Theme, iced::Renderer> for Graph {
    fn size(&self) -> Size<Length> {
        Size::new(self.width, Length::Fixed(self.height))
    }

    fn layout(
        &mut self,
        _: &mut Tree,
        _: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        layout::atomic(limits, self.width, self.height)
    }

    fn draw(
        &self,
        _: &Tree,
        r: &mut iced::Renderer,
        _: &iced::Theme,
        _: &renderer::Style,
        layout: Layout<'_>,
        _: mouse::Cursor,
        _: &Rectangle,
    ) {
        let b = layout.bounds();
        let mut fill = |x: f32, y: f32, w: f32, h: f32, color: Color| {
            r.fill_quad(
                renderer::Quad {
                    bounds: Rectangle::new(Point::new(x, y), Size::new(w, h)),
                    ..renderer::Quad::default()
                },
                Background::Color(color),
            );
        };
        fill(b.x, b.y, b.width, b.height, self.back);
        if self.lines {
            for i in 0..=4 {
                let y = (b.y + i as f32 * (b.height - 1.0) / 4.0).round();
                fill(b.x, y, b.width, 1.0, self.grid);
            }
        }
        let n = self.values.len();
        if n == 0 || self.top <= 0.0 {
            return;
        }
        let step = 2.0;
        let columns = (b.width / step) as usize;
        let wash = Color {
            a: 0.18,
            ..self.color
        };
        let mut before: Option<f32> = None;
        for c in 0..columns {
            // Readings before the newest, for this column.
            let ago = (columns - 1 - c) as f32 / columns as f32 * self.span as f32;
            let Some(i) = (n - 1).checked_sub(ago as usize) else {
                continue;
            };
            let next = (i + 1).min(n - 1);
            let part = 1.0 - ago.fract();
            let v = if ago.fract() > 0.0 && i > 0 {
                self.values[i - 1] + (self.values[i] - self.values[i - 1]) * part
            } else {
                self.values[i.min(next)]
            };
            if !v.is_finite() {
                before = None;
                continue;
            }
            let h = (v / self.top).clamp(0.0, 1.0) * (b.height - 2.0);
            let y = b.y + b.height - 1.0 - h;
            let x = b.x + c as f32 * step;
            fill(x, y, step, b.y + b.height - y, wash);
            let from = before.unwrap_or(y);
            fill(x, y.min(from), step, (y - from).abs() + 1.5, self.color);
            before = Some(y);
        }
    }
}

impl<'a, M: 'a> From<Graph> for Element<'a, M> {
    fn from(g: Graph) -> Self {
        Element::new(g)
    }
}
