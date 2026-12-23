//! The terminal widget: draws the row pictures and the cursor, and reports
//! what the mouse does. It draws nothing on its own unless the cursor is
//! gliding.

use crate::config::CursorShape;
use iced::{
    Color, Element, Event, Length, Rectangle, Size, Vector,
    advanced::{
        Clipboard, InputMethod, Layout, Renderer as _, Shell, Widget, image,
        image::Renderer as _,
        input_method, layout, renderer,
        widget::{Tree, tree},
    },
    mouse, window,
};
use nexus_motion::Spring;
use std::time::{Duration, Instant};

/// Space between the text and the edge of its pane, in logical pixels.
pub const PAD_X: f32 = 14.0;
pub const PAD_Y: f32 = 8.0;
const GLIDE: Duration = Duration::from_millis(80);

#[derive(Debug, Clone)]
pub struct RowImage {
    pub handle: image::Handle,
    /// In physical pixels.
    pub width: u32,
}

#[derive(Debug, Clone)]
pub struct Cursor {
    /// Logical pixels inside the text area.
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub shape: CursorShape,
    pub color: Color,
    /// The character under a block cursor, in the background colour.
    pub under: Option<RowImage>,
    pub visible: bool,
}

/// What one pane shows. Everything is already in logical pixels.
#[derive(Debug, Clone, Default)]
pub struct Frame {
    /// Top of each picture.
    pub rows: Vec<(f32, Option<RowImage>)>,
    /// The size of the opaque rows from the text's top left corner.
    pub covered: Option<Size>,
    pub background: Color,
    pub cursor: Option<Cursor>,
    pub cell: Size,
    pub scale: f32,
    pub padding: (f32, f32),
    /// Thumb of the scroll bar: top and height as parts of the pane.
    pub scrollbar: Option<(f32, f32)>,
    /// White veil for the visible bell.
    /// The visual bell: a veil of the text colour, seen on light and dark.
    pub flash: Option<Color>,
    pub focused: bool,
    /// Accent line round the pane when a tab is split.
    pub outline: Option<Color>,
    pub glide: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Act {
    /// The room for text, in logical pixels.
    Sized(Size),
    Down(mouse::Button, iced::Point),
    Up(mouse::Button, iced::Point),
    Move(iced::Point, bool),
    Left,
    /// Lines from a wheel (positive is up).
    Wheel(f32),
    /// Pixels from a touchpad.
    Pan(f32),
}

pub struct View<'a, Message> {
    pub frame: &'a Frame,
    pub on: Box<dyn Fn(Act) -> Message + 'a>,
    /// Characters typed through an input method.
    pub on_commit: Box<dyn Fn(String) -> Message + 'a>,
}

#[derive(Default)]
struct State {
    size: Size,
    scale: f32,
    held: bool,
    inside: bool,
    spring: Option<(Spring, Spring)>,
    now: Duration,
    epoch: Option<Instant>,
}

impl State {
    fn clock(&mut self) -> Duration {
        self.epoch.get_or_insert_with(Instant::now).elapsed()
    }
}

impl<Message> Widget<Message, iced::Theme, iced::Renderer> for View<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Fill)
    }

    fn layout(
        &mut self,
        _: &mut Tree,
        _: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        layout::Node::new(limits.max())
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _: &iced::Renderer,
        _: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        _: &Rectangle,
    ) {
        let state = tree.state.downcast_mut::<State>();
        let bounds = layout.bounds();
        let size = bounds.size();
        if size != state.size || self.frame.scale != state.scale {
            state.size = size;
            state.scale = self.frame.scale;
            let (px, py) = self.frame.padding;
            shell.publish((self.on)(Act::Sized(Size::new(
                (size.width - 2.0 * px).max(0.0),
                (size.height - 2.0 * py).max(0.0),
            ))));
        }
        let local = |p: iced::Point| {
            iced::Point::new(
                p.x - bounds.x - self.frame.padding.0,
                p.y - bounds.y - self.frame.padding.1,
            )
        };
        match event {
            Event::Window(window::Event::RedrawRequested(_)) => {
                state.now = state.clock();
                if let Some(c) = &self.frame.cursor {
                    let now = state.now;
                    let (x, y) = state.spring.get_or_insert_with(|| {
                        (
                            Spring::new(c.x.into(), c.x.into(), now, GLIDE),
                            Spring::new(c.y.into(), c.y.into(), now, GLIDE),
                        )
                    });
                    for (s, to) in [(&mut *x, f64::from(c.x)), (&mut *y, f64::from(c.y))] {
                        if s.target() != to {
                            // Long jumps and a turned-off glide go straight there.
                            if self.frame.glide && (to - s.target()).abs() < 200.0 {
                                s.retarget(to, now);
                            } else {
                                *s = Spring::new(to, to, now, GLIDE);
                            }
                        }
                    }
                    if !x.is_done(now) || !y.is_done(now) {
                        shell.request_redraw();
                    }
                }
                if self.frame.focused {
                    let at = self
                        .frame
                        .cursor
                        .as_ref()
                        .map_or((0.0, 0.0), |c| (c.x, c.y));
                    shell.request_input_method(&InputMethod::Enabled {
                        cursor: Rectangle::new(
                            iced::Point::new(
                                bounds.x + self.frame.padding.0 + at.0,
                                bounds.y + self.frame.padding.1 + at.1,
                            ),
                            self.frame.cell,
                        ),
                        purpose: input_method::Purpose::Terminal,
                        preedit: None::<input_method::Preedit<String>>,
                    });
                }
            }
            Event::InputMethod(input_method::Event::Commit(text)) if self.frame.focused => {
                shell.publish((self.on_commit)(text.clone()));
                shell.capture_event();
            }
            Event::Mouse(mouse::Event::ButtonPressed(button)) => {
                if let Some(p) = cursor.position_over(bounds) {
                    state.held = true;
                    shell.publish((self.on)(Act::Down(*button, local(p))));
                    shell.capture_event();
                }
            }
            Event::Mouse(mouse::Event::ButtonReleased(button)) => {
                if state.held
                    && let Some(p) = cursor.position()
                {
                    state.held = false;
                    shell.publish((self.on)(Act::Up(*button, local(p))));
                }
            }
            Event::Mouse(mouse::Event::CursorMoved { .. }) => {
                let over = cursor.position_over(bounds).is_some();
                if (state.held || over)
                    && let Some(p) = cursor.position()
                {
                    state.inside = true;
                    shell.publish((self.on)(Act::Move(local(p), state.held)));
                } else if state.inside {
                    state.inside = false;
                    shell.publish((self.on)(Act::Left));
                }
            }
            Event::Mouse(mouse::Event::WheelScrolled { delta })
                if cursor.position_over(bounds).is_some() =>
            {
                shell.publish((self.on)(match *delta {
                    mouse::ScrollDelta::Lines { y, .. } => Act::Wheel(y),
                    mouse::ScrollDelta::Pixels { y, .. } => Act::Pan(y),
                }));
                shell.capture_event();
            }
            _ => {}
        }
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut iced::Renderer,
        _: &iced::Theme,
        _: &renderer::Style,
        layout: Layout<'_>,
        _: mouse::Cursor,
        _: &Rectangle,
    ) {
        let state = tree.state.downcast_ref::<State>();
        crate::app::frame_drawn();
        let f = self.frame;
        let bounds = layout.bounds();
        let scale = f.scale.max(0.1);
        let fill = |r: &mut iced::Renderer, b: Rectangle, c: Color| {
            r.fill_quad(
                renderer::Quad {
                    bounds: b,
                    ..renderer::Quad::default()
                },
                c,
            );
        };
        renderer.with_layer(bounds, |renderer| {
            // Whole physical pixels, so that text stays sharp.
            let snap = |v: f32| (v * scale).round() / scale;
            let origin = Vector::new(snap(bounds.x + f.padding.0), snap(bounds.y + f.padding.1));
            // Opaque rows cover the middle, so only the margins need paint:
            // filling under them costs more than drawing them.
            match f.covered {
                Some(size) => {
                    let end = origin + Vector::new(size.width, size.height);
                    let strip =
                        |renderer: &mut iced::Renderer, x0: f32, y0: f32, x1: f32, y1: f32| {
                            if x1 > x0 && y1 > y0 {
                                let area = Rectangle {
                                    x: x0,
                                    y: y0,
                                    width: x1 - x0,
                                    height: y1 - y0,
                                };
                                fill(renderer, area, f.background);
                            }
                        };
                    let (right, bottom) = (bounds.x + bounds.width, bounds.y + bounds.height);
                    strip(renderer, bounds.x, bounds.y, right, origin.y);
                    strip(renderer, bounds.x, end.y, right, bottom);
                    strip(renderer, bounds.x, origin.y, origin.x, end.y);
                    strip(renderer, end.x, origin.y, right, end.y);
                }
                None => fill(renderer, bounds, f.background),
            }
            let picture = |renderer: &mut iced::Renderer, img: &RowImage, x: f32, y: f32| {
                let area = Rectangle {
                    x: origin.x + x,
                    y: origin.y + y,
                    width: img.width as f32 / scale,
                    height: f.cell.height,
                };
                renderer.draw_image(
                    image::Image::new(img.handle.clone())
                        .filter_method(image::FilterMethod::Nearest),
                    area,
                    bounds,
                );
            };
            for (y, img) in &f.rows {
                if let Some(img) = img {
                    picture(renderer, img, 0.0, snap(*y));
                }
            }
            if let Some(c) = f.cursor.as_ref().filter(|c| c.visible) {
                let (x, y) = state.spring.map_or((c.x, c.y), |(x, y)| {
                    (x.value(state.now) as f32, y.value(state.now) as f32)
                });
                let at = Rectangle::new(
                    iced::Point::new(origin.x + snap(x), origin.y + snap(y)),
                    Size::new(c.w, f.cell.height),
                );
                renderer.with_layer(bounds, |renderer| match c.shape {
                    CursorShape::Block if f.focused => {
                        fill(renderer, at, c.color);
                        if let Some(img) = &c.under {
                            renderer.with_layer(at, |renderer| {
                                picture(renderer, img, snap(x), snap(y))
                            });
                        }
                    }
                    CursorShape::Block => {
                        renderer.fill_quad(
                            renderer::Quad {
                                bounds: at,
                                border: iced::Border {
                                    color: c.color,
                                    width: 1.0,
                                    radius: 0.into(),
                                },
                                ..renderer::Quad::default()
                            },
                            Color::TRANSPARENT,
                        );
                    }
                    CursorShape::Beam => {
                        fill(
                            renderer,
                            Rectangle {
                                width: snap(2.0).max(1.0 / scale),
                                ..at
                            },
                            c.color,
                        );
                    }
                    CursorShape::Underline => fill(
                        renderer,
                        Rectangle {
                            y: at.y + at.height - 3.0,
                            height: 2.0,
                            ..at
                        },
                        c.color,
                    ),
                });
            }
            renderer.with_layer(bounds, |renderer| {
                if let Some((top, height)) = f.scrollbar {
                    let bar = Rectangle {
                        x: bounds.x + bounds.width - 6.0,
                        y: bounds.y + top * bounds.height,
                        width: 4.0,
                        height: (height * bounds.height).max(16.0),
                    };
                    renderer.fill_quad(
                        renderer::Quad {
                            bounds: bar,
                            border: iced::Border {
                                radius: 2.0.into(),
                                ..Default::default()
                            },
                            ..renderer::Quad::default()
                        },
                        Color {
                            a: 0.45,
                            ..Color::from_rgb8(128, 150, 140)
                        },
                    );
                }
                if let Some(veil) = f.flash {
                    fill(renderer, bounds, veil);
                }
                if let Some(color) = f.outline {
                    fill(
                        renderer,
                        Rectangle {
                            height: 2.0,
                            ..bounds
                        },
                        color,
                    );
                }
            });
        });
    }

    fn mouse_interaction(
        &self,
        _: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _: &Rectangle,
        _: &iced::Renderer,
    ) -> mouse::Interaction {
        if cursor.is_over(layout.bounds()) {
            mouse::Interaction::Text
        } else {
            mouse::Interaction::None
        }
    }
}

impl<'a, Message: 'a> From<View<'a, Message>> for Element<'a, Message> {
    fn from(v: View<'a, Message>) -> Self {
        Element::new(v)
    }
}
