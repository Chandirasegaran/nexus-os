//! A filled line over time. It is painted into one picture: hundreds of small
//! boxes are very slow for the software renderer.

use iced::advanced::image::{Handle, Image, Renderer as _};
use iced::advanced::widget::{Tree, tree};
use iced::advanced::{Layout, Widget, layout, renderer};
use iced::{Color, Element, Length, Rectangle, Size, mouse};
use std::hash::{DefaultHasher, Hash, Hasher};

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

/// The picture, and what it was painted from.
#[derive(Default)]
struct Painted(Option<(u64, Handle)>);

struct Canvas {
    pixels: Vec<u8>,
    width: usize,
    height: usize,
}

impl Canvas {
    fn fill(&mut self, x: usize, y: f32, w: usize, h: f32, color: Color) {
        let from = (y.max(0.0) as usize).min(self.height);
        let to = ((y + h).max(0.0).round() as usize).min(self.height);
        let top = color.into_rgba8();
        let a = color.a.clamp(0.0, 1.0);
        for row in from..to {
            for col in x..(x + w).min(self.width) {
                let p = &mut self.pixels[(row * self.width + col) * 4..][..4];
                let under = f32::from(p[3]) / 255.0;
                let out = a + under * (1.0 - a);
                if out <= 0.0 {
                    continue;
                }
                for i in 0..3 {
                    let mixed = f32::from(top[i]) * a + f32::from(p[i]) * under * (1.0 - a);
                    p[i] = (mixed / out) as u8;
                }
                p[3] = (out * 255.0) as u8;
            }
        }
    }
}

impl Graph {
    fn paint(&self, width: usize, height: usize) -> Handle {
        let mut c = Canvas {
            pixels: vec![0; width * height * 4],
            width,
            height,
        };
        let tall = height as f32;
        c.fill(0, 0.0, width, tall, self.back);
        if self.lines {
            for i in 0..=4 {
                let y = (i as f32 * (tall - 1.0) / 4.0).round();
                c.fill(0, y, width, 1.0, self.grid);
            }
        }
        let n = self.values.len();
        if n > 0 && self.top > 0.0 {
            let step = 2;
            let columns = width / step;
            let wash = Color {
                a: 0.18,
                ..self.color
            };
            let mut before: Option<f32> = None;
            for column in 0..columns {
                // Readings before the newest, for this column.
                let ago = (columns - 1 - column) as f32 / columns as f32 * self.span as f32;
                let Some(i) = (n - 1).checked_sub(ago as usize) else {
                    continue;
                };
                let v = if ago.fract() > 0.0 && i > 0 {
                    let part = 1.0 - ago.fract();
                    self.values[i - 1] + (self.values[i] - self.values[i - 1]) * part
                } else {
                    self.values[i]
                };
                if !v.is_finite() {
                    before = None;
                    continue;
                }
                let h = (v / self.top).clamp(0.0, 1.0) * (tall - 2.0);
                let y = tall - 1.0 - h;
                let x = column * step;
                c.fill(x, y, step, tall - y, wash);
                let from = before.unwrap_or(y);
                c.fill(x, y.min(from), step, (y - from).abs() + 1.5, self.color);
                before = Some(y);
            }
        }
        Handle::from_rgba(width as u32, height as u32, c.pixels)
    }

    fn stamp(&self, width: usize, height: usize) -> u64 {
        let mut h = DefaultHasher::new();
        (width, height, self.span, self.top.to_bits(), self.lines).hash(&mut h);
        for v in &self.values {
            v.to_bits().hash(&mut h);
        }
        for color in [self.color, self.grid, self.back] {
            color.into_rgba8().hash(&mut h);
        }
        h.finish()
    }
}

impl<M> Widget<M, iced::Theme, iced::Renderer> for Graph {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Painted>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(Painted::default())
    }

    fn size(&self) -> Size<Length> {
        Size::new(self.width, Length::Fixed(self.height))
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        _: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let node = layout::atomic(limits, self.width, self.height);
        let size = node.size();
        let (w, h) = (
            (size.width.round() as usize).clamp(1, 4096),
            (size.height.round() as usize).clamp(1, 1024),
        );
        let stamp = self.stamp(w, h);
        let painted = tree.state.downcast_mut::<Painted>();
        if painted.0.as_ref().is_none_or(|p| p.0 != stamp) {
            painted.0 = Some((stamp, self.paint(w, h)));
        }
        node
    }

    fn draw(
        &self,
        tree: &Tree,
        r: &mut iced::Renderer,
        _: &iced::Theme,
        _: &renderer::Style,
        layout: Layout<'_>,
        _: mouse::Cursor,
        _: &Rectangle,
    ) {
        if let Some((_, handle)) = &tree.state.downcast_ref::<Painted>().0 {
            let b = layout.bounds();
            r.draw_image(Image::new(handle.clone()), b, b);
        }
    }
}

impl<'a, M: 'a> From<Graph> for Element<'a, M> {
    fn from(g: Graph) -> Self {
        Element::new(g)
    }
}
