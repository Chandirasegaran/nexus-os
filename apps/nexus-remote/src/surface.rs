//! The other side's screen in the window, and the keyboard and mouse that go
//! back to it. The picture is kept in tiles so that only changed ones are made
//! again and drawn.

use crate::engine::{Area, Screen, scancode};
use iced::{
    Element, Event, Length, Point, Rectangle, Size, Vector,
    advanced::{
        Clipboard, Layout, Shell, Widget,
        image::{self, FilterMethod, Renderer as _},
        layout, mouse, renderer,
        widget::{Tree, tree},
    },
    keyboard::{self, key},
    window,
};
use ironrdp::input::{MouseButton, MousePosition, Operation, WheelRotations};

const TILE: u16 = 256;

#[derive(Default)]
pub struct Tiles {
    pub width: u16,
    pub height: u16,
    tiles: Vec<image::Handle>,
}

impl Tiles {
    fn columns(&self) -> u16 {
        self.width.div_ceil(TILE)
    }

    fn place(&self, index: usize) -> Area {
        let columns = usize::from(self.columns());
        let x = (index % columns) as u16 * TILE;
        let y = (index / columns) as u16 * TILE;
        Area {
            x,
            y,
            width: TILE.min(self.width - x),
            height: TILE.min(self.height - y),
        }
    }

    pub fn update(&mut self, screen: &mut Screen) {
        let changes = screen.changes();
        let new = (screen.width, screen.height) != (self.width, self.height);
        if new {
            (self.width, self.height) = (screen.width, screen.height);
            self.tiles.clear();
        }
        let count = usize::from(self.columns()) * usize::from(self.height.div_ceil(TILE));
        for i in 0..count {
            let t = self.place(i);
            let touched = |a: &Area| {
                a.x < t.x + t.width
                    && t.x < a.x + a.width
                    && a.y < t.y + t.height
                    && t.y < a.y + a.height
            };
            if !new && !changes.iter().any(touched) {
                continue;
            }
            let mut pixels = Vec::with_capacity(usize::from(t.width) * usize::from(t.height) * 4);
            for row in t.y..t.y + t.height {
                let at = (usize::from(row) * usize::from(self.width) + usize::from(t.x)) * 4;
                pixels.extend_from_slice(&screen.rgba[at..at + usize::from(t.width) * 4]);
            }
            // The fourth byte is not a transparency here.
            pixels.iter_mut().skip(3).step_by(4).for_each(|a| *a = 255);
            let handle = image::Handle::from_rgba(u32::from(t.width), u32::from(t.height), pixels);
            match self.tiles.get_mut(i) {
                Some(old) => *old = handle,
                None => self.tiles.push(handle),
            }
        }
    }
}

#[derive(Debug, Clone)]
pub enum Input {
    Send(Vec<Operation>),
    /// The keyboard left: nothing may stay pressed.
    Release,
    /// The keyboard came, or the view is new.
    Focus,
    /// The room there is for the picture, in the window's own measure.
    Room(Size),
    /// Ctrl+Alt+Enter.
    FullScreen,
}

/// Where a picture of `width` by `height` pixels goes in `bounds`: in its true
/// size in the middle, or made smaller to fit.
pub fn fit(width: u16, height: u16, scale: f32, bounds: Rectangle) -> (Rectangle, f32) {
    let w = f32::from(width) / scale;
    let h = f32::from(height) / scale;
    let k = (bounds.width / w).min(bounds.height / h).min(1.0);
    let size = Size::new(w * k, h * k);
    let at = Point::new(
        (bounds.x + (bounds.width - size.width) / 2.0).round(),
        (bounds.y + (bounds.height - size.height) / 2.0).round(),
    );
    // Window units for one pixel of the picture.
    (Rectangle::new(at, size), k / scale)
}

fn pixel(p: Point, place: Rectangle, unit: f32, width: u16, height: u16) -> MousePosition {
    let along = |v: f32, side: u16| (v / unit).clamp(0.0, f32::from(side.saturating_sub(1))) as u16;
    MousePosition {
        x: along(p.x - place.x, width),
        y: along(p.y - place.y, height),
    }
}

/// The wheel in RDP's measure, 120 to a notch, in pieces the protocol holds.
fn wheel(is_vertical: bool, amount: f32) -> impl Iterator<Item = Operation> {
    let mut left = amount.clamp(-1200.0, 1200.0) as i16;
    std::iter::from_fn(move || {
        let step = left.clamp(-255, 255);
        left -= step;
        (step != 0).then_some(Operation::WheelRotations(WheelRotations {
            is_vertical,
            rotation_units: step,
        }))
    })
}

#[derive(Default)]
struct State {
    room: Option<Size>,
}

pub struct Surface<'a, M> {
    pub tiles: &'a Tiles,
    /// Window units to pixels.
    pub scale: f32,
    /// A sheet is over the picture: nothing goes across.
    pub deaf: bool,
    pub on: fn(Input) -> M,
}

impl<M> Widget<M, iced::Theme, iced::Renderer> for Surface<'_, M> {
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
        shell: &mut Shell<'_, M>,
        _: &Rectangle,
    ) {
        let state = tree.state.downcast_mut::<State>();
        let bounds = layout.bounds();
        let (width, height) = (self.tiles.width, self.tiles.height);
        let (place, unit) = fit(width.max(1), height.max(1), self.scale, bounds);
        let at = |p: Point| pixel(p, place, unit, width, height);
        let mut send = |shell: &mut Shell<'_, M>, operations: Vec<Operation>| {
            shell.publish((self.on)(Input::Send(operations)));
            shell.capture_event();
        };
        match event {
            Event::Window(window::Event::RedrawRequested(_)) => {
                if state.room != Some(bounds.size()) {
                    if state.room.is_none() {
                        shell.publish((self.on)(Input::Focus));
                    }
                    state.room = Some(bounds.size());
                    shell.publish((self.on)(Input::Room(bounds.size())));
                }
            }
            _ if self.deaf => {}
            Event::Window(window::Event::Unfocused) => shell.publish((self.on)(Input::Release)),
            Event::Window(window::Event::Focused) => shell.publish((self.on)(Input::Focus)),
            Event::Keyboard(keyboard::Event::KeyPressed {
                physical_key: key::Physical::Code(code),
                modifiers,
                ..
            }) => {
                if *code == key::Code::Enter && modifiers.control() && modifiers.alt() {
                    shell.publish((self.on)(Input::FullScreen));
                    shell.capture_event();
                    return;
                }
                // Ctrl+Alt+End is Ctrl+Alt+Delete on the other side, as in
                // other RDP programs; this computer keeps the real one.
                let code = match code {
                    key::Code::End if modifiers.control() && modifiers.alt() => key::Code::Delete,
                    c => *c,
                };
                if let Some(s) = scancode(code) {
                    send(shell, vec![Operation::KeyPressed(s)]);
                }
            }
            Event::Keyboard(keyboard::Event::KeyReleased {
                physical_key: key::Physical::Code(code),
                ..
            }) => {
                if let Some(s) = scancode(*code) {
                    send(shell, vec![Operation::KeyReleased(s)]);
                }
            }
            Event::Mouse(mouse::Event::CursorMoved { .. }) => {
                if let Some(p) = cursor.position_over(bounds) {
                    send(shell, vec![Operation::MouseMove(at(p))]);
                }
            }
            Event::Mouse(
                e @ (mouse::Event::ButtonPressed(b) | mouse::Event::ButtonReleased(b)),
            ) => {
                let button = match b {
                    mouse::Button::Left => MouseButton::Left,
                    mouse::Button::Middle => MouseButton::Middle,
                    mouse::Button::Right => MouseButton::Right,
                    mouse::Button::Back => MouseButton::X1,
                    mouse::Button::Forward => MouseButton::X2,
                    mouse::Button::Other(_) => return,
                };
                if matches!(e, mouse::Event::ButtonReleased(_)) {
                    // Also when the pointer has left, or it stays held there.
                    send(shell, vec![Operation::MouseButtonReleased(button)]);
                } else if let Some(p) = cursor.position_over(bounds) {
                    send(
                        shell,
                        vec![
                            Operation::MouseMove(at(p)),
                            Operation::MouseButtonPressed(button),
                        ],
                    );
                }
            }
            Event::Mouse(mouse::Event::WheelScrolled { delta }) => {
                if cursor.position_over(bounds).is_some() {
                    let (x, y) = match delta {
                        mouse::ScrollDelta::Lines { x, y } => (x * 120.0, y * 120.0),
                        mouse::ScrollDelta::Pixels { x, y } => (x * 8.0, y * 8.0),
                    };
                    let turns: Vec<_> = wheel(true, y).chain(wheel(false, -x)).collect();
                    send(shell, turns);
                }
            }
            _ => {}
        }
    }

    fn draw(
        &self,
        _: &Tree,
        renderer: &mut iced::Renderer,
        _: &iced::Theme,
        _: &renderer::Style,
        layout: Layout<'_>,
        _: mouse::Cursor,
        _: &Rectangle,
    ) {
        if self.tiles.tiles.is_empty() {
            return;
        }
        let bounds = layout.bounds();
        let (place, unit) = fit(self.tiles.width, self.tiles.height, self.scale, bounds);
        for (i, handle) in self.tiles.tiles.iter().enumerate() {
            let t = self.tiles.place(i);
            let rect = Rectangle::new(
                Point::ORIGIN,
                Size::new(f32::from(t.width) * unit, f32::from(t.height) * unit),
            ) + Vector::new(
                place.x + f32::from(t.x) * unit,
                place.y + f32::from(t.y) * unit,
            );
            renderer.draw_image(
                image::Image::new(handle.clone()).filter_method(FilterMethod::Nearest),
                rect,
                bounds,
            );
        }
    }

    fn mouse_interaction(
        &self,
        _: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _: &Rectangle,
        _: &iced::Renderer,
    ) -> mouse::Interaction {
        // The other side draws its own pointer into the picture.
        let (place, _) = fit(
            self.tiles.width.max(1),
            self.tiles.height.max(1),
            self.scale,
            layout.bounds(),
        );
        if !self.deaf && !self.tiles.tiles.is_empty() && cursor.is_over(place) {
            mouse::Interaction::Hidden
        } else {
            mouse::Interaction::default()
        }
    }
}

impl<'a, M: 'a> From<Surface<'a, M>> for Element<'a, M> {
    fn from(surface: Surface<'a, M>) -> Self {
        Element::new(surface)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_picture_is_placed_and_the_pointer_follows() {
        let bounds = Rectangle::new(Point::new(0.0, 40.0), Size::new(1000.0, 600.0));
        // Small enough: its true size, in the middle.
        let (place, unit) = fit(800, 500, 1.0, bounds);
        assert_eq!(
            place,
            Rectangle::new(Point::new(100.0, 90.0), Size::new(800.0, 500.0))
        );
        assert_eq!(unit, 1.0);
        let p = pixel(Point::new(110.0, 100.0), place, unit, 800, 500);
        assert_eq!((p.x, p.y), (10, 10));
        let p = pixel(Point::new(0.0, 0.0), place, unit, 800, 500);
        assert_eq!((p.x, p.y), (0, 0));
        // Too large: halved, and the pointer goes across doubled.
        let (place, unit) = fit(2000, 1000, 1.0, bounds);
        assert_eq!((place.width, unit), (1000.0, 0.5));
        let p = pixel(Point::new(999.0, place.y + 1.0), place, unit, 2000, 1000);
        assert_eq!((p.x, p.y), (1998, 2));
    }

    #[test]
    fn wheel_is_split() {
        assert_eq!(wheel(true, 600.0).count(), 3);
        assert_eq!(wheel(true, 0.0).count(), 0);
        assert_eq!(wheel(true, -120.0).count(), 1);
    }
}
