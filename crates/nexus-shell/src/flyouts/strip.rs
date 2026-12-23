//! A window onto pages laid side by side: it clips them, shows the part at
//! `offset`, and tells of a sideways swipe or a turn of the wheel.

use crate::app::Message;
use iced::{
    Element, Event, Length, Point, Rectangle, Size,
    advanced::{
        Clipboard, Layout, Renderer as _, Shell, Widget, layout, renderer,
        widget::{Operation, Tree, tree},
    },
    mouse, touch,
};

/// What the pointer or a finger did to the pages.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Swipe {
    /// How far the pages have been pulled sideways.
    Pull(f32),
    Let(f32),
    /// One notch of the wheel: 1 on, -1 back.
    Notch(i32),
}

/// A press that moves less than this is a click.
const SLOP: f32 = 8.0;
/// How far a touchpad scrolls for one page.
const NOTCH: f32 = 50.0;

pub struct Strip<'a> {
    content: Element<'a, Message>,
    size: Size,
    offset: f32,
    swipes: bool,
    /// The wheel turns pages over this much of the height.
    wheel: f32,
    on: fn(Swipe) -> Message,
}

impl<'a> Strip<'a> {
    pub fn new(
        content: impl Into<Element<'a, Message>>,
        width: f32,
        height: f32,
        on: fn(Swipe) -> Message,
    ) -> Self {
        Self {
            content: content.into(),
            size: Size::new(width, height),
            offset: 0.0,
            swipes: false,
            wheel: height,
            on,
        }
    }

    pub fn swipes(mut self, offset: f32) -> Self {
        self.offset = offset;
        self.swipes = true;
        self
    }

    pub fn wheel_over(mut self, height: f32) -> Self {
        self.wheel = height;
        self
    }
}

#[derive(Default)]
struct State {
    from: Option<Point>,
    pulling: bool,
    wheel: f32,
}

impl Widget<Message, iced::Theme, iced::Renderer> for Strip<'_> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn size(&self) -> Size<Length> {
        Size::new(
            Length::Fixed(self.size.width),
            Length::Fixed(self.size.height),
        )
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &iced::Renderer,
        _: &layout::Limits,
    ) -> layout::Node {
        // The pages may be far wider than what shows of them.
        let room = layout::Limits::new(Size::ZERO, Size::new(f32::INFINITY, self.size.height));
        let child = self
            .content
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, &room)
            .move_to(Point::new(-self.offset, 0.0));
        layout::Node::with_children(self.size, vec![child])
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn Operation,
    ) {
        if let Some(child) = layout.children().next() {
            self.content
                .as_widget_mut()
                .operate(&mut tree.children[0], child, renderer, operation);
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
        shell: &mut Shell<'_, Message>,
        _: &Rectangle,
    ) {
        let bounds = layout.bounds();
        let state = tree.state.downcast_mut::<State>();
        let mut below = if cursor.is_over(bounds) {
            cursor
        } else {
            mouse::Cursor::Unavailable
        };
        let (down, moved, up) = match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                (cursor.position_over(bounds), None, false)
            }
            Event::Mouse(mouse::Event::CursorMoved { position }) => (None, Some(*position), false),
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => (None, None, true),
            Event::Touch(touch::Event::FingerPressed { position, .. }) => {
                (Some(*position).filter(|p| bounds.contains(*p)), None, false)
            }
            Event::Touch(touch::Event::FingerMoved { position, .. }) => {
                (None, Some(*position), false)
            }
            Event::Touch(touch::Event::FingerLifted { .. } | touch::Event::FingerLost { .. }) => {
                (None, None, true)
            }
            _ => (None, None, false),
        };
        if self.swipes {
            if down.is_some() {
                state.from = down;
                state.pulling = false;
            }
            if let (Some(from), Some(at)) = (state.from, moved) {
                let pull = at.x - from.x;
                state.pulling |= pull.abs() > SLOP && pull.abs() > (at.y - from.y).abs();
                if state.pulling {
                    shell.publish((self.on)(Swipe::Pull(pull)));
                    shell.capture_event();
                    return;
                }
            }
            if up {
                let from = state.from.take();
                if std::mem::take(&mut state.pulling) {
                    let at = match event {
                        Event::Touch(touch::Event::FingerLifted { position, .. }) => {
                            Some(*position)
                        }
                        _ => cursor.position(),
                    };
                    let pull = at.zip(from).map_or(0.0, |(a, f)| a.x - f.x);
                    shell.publish((self.on)(Swipe::Let(pull)));
                    // The tile under it is let go of without being pressed.
                    below = mouse::Cursor::Unavailable;
                }
            }
        }
        if let Event::Mouse(mouse::Event::WheelScrolled { delta }) = event
            && cursor
                .position_in(bounds)
                .is_some_and(|p| p.y <= self.wheel)
        {
            let notch = match *delta {
                mouse::ScrollDelta::Lines { x, y } => {
                    let d = if y.abs() >= x.abs() { y } else { x };
                    if d == 0.0 { 0.0 } else { -d.signum() }
                }
                mouse::ScrollDelta::Pixels { x, y } => {
                    state.wheel -= if y.abs() >= x.abs() { y } else { x };
                    if state.wheel.abs() < NOTCH {
                        0.0
                    } else {
                        std::mem::take(&mut state.wheel).signum()
                    }
                }
            };
            if notch != 0.0 {
                shell.publish((self.on)(Swipe::Notch(notch as i32)));
            }
            shell.capture_event();
            return;
        }
        if let Some(child) = layout.children().next() {
            self.content.as_widget_mut().update(
                &mut tree.children[0],
                event,
                child,
                below,
                renderer,
                clipboard,
                shell,
                &bounds,
            );
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _: &Rectangle,
        renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        let bounds = layout.bounds();
        match layout.children().next() {
            Some(child) if cursor.is_over(bounds) => self.content.as_widget().mouse_interaction(
                &tree.children[0],
                child,
                cursor,
                &bounds,
                renderer,
            ),
            _ => mouse::Interaction::default(),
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
        let (Some(bounds), Some(child)) = (
            layout.bounds().intersection(viewport),
            layout.children().next(),
        ) else {
            return;
        };
        let cursor = if cursor.is_over(bounds) {
            cursor
        } else {
            mouse::Cursor::Unavailable
        };
        renderer.with_layer(bounds, |renderer| {
            self.content.as_widget().draw(
                &tree.children[0],
                renderer,
                theme,
                style,
                child,
                cursor,
                &bounds,
            );
        });
    }
}

impl<'a> From<Strip<'a>> for Element<'a, Message> {
    fn from(strip: Strip<'a>) -> Self {
        Element::new(strip)
    }
}
