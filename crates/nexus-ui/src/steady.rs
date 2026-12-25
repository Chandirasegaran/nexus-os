//! Every event with the place the pointer had at that event.
//!
//! iced handles all events that wait at once, and gives each of them the place
//! where the pointer is after the last one. On a busy computer a press and the
//! movement after it arrive together, and the press then lands on whatever is
//! under the end of the movement. [`steady`], put around the whole view of a
//! window, remembers the place from the events themselves.

use iced::{
    Element, Event, Length, Point, Rectangle, Size, Vector,
    advanced::{
        Clipboard, Layout, Shell, Widget, layout, mouse, overlay, renderer,
        widget::{Operation, Tree, tree},
    },
    touch,
};
use std::sync::atomic::{AtomicU32, Ordering};

/// Where the pointer or a finger last was along any window of this program,
/// for menus that open there. Also right when the pointer came onto a window
/// and was pressed without moving on it.
static LAST_X: AtomicU32 = AtomicU32::new(0);

pub fn pointer_x() -> f32 {
    f32::from_bits(LAST_X.load(Ordering::Relaxed))
}

/// Put around the whole view of a window.
pub fn steady<'a, Message: 'a>(view: impl Into<Element<'a, Message>>) -> Element<'a, Message> {
    Element::new(Steady { view: view.into() })
}

struct Steady<'a, Message> {
    view: Element<'a, Message>,
}

/// Where the pointer was at the last event that says so.
#[derive(Default)]
struct Last(Option<Point>);

impl Last {
    fn at(&mut self, event: &Event, given: mouse::Cursor) -> mouse::Cursor {
        match event {
            Event::Mouse(mouse::Event::CursorMoved { position })
            | Event::Touch(
                touch::Event::FingerPressed { position, .. }
                | touch::Event::FingerMoved { position, .. }
                | touch::Event::FingerLifted { position, .. },
            ) => self.0 = Some(*position),
            Event::Mouse(mouse::Event::CursorEntered | mouse::Event::CursorLeft) => self.0 = None,
            _ => {}
        }
        match (given, self.0) {
            // Anything else means that something lies over the view.
            (mouse::Cursor::Available(_), Some(at)) => mouse::Cursor::Available(at),
            _ => given,
        }
    }
}

impl<Message> Widget<Message, iced::Theme, iced::Renderer> for Steady<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Last>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(Last::default())
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.view)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.view));
    }

    fn size(&self) -> Size<Length> {
        self.view.as_widget().size()
    }

    fn size_hint(&self) -> Size<Length> {
        self.view.as_widget().size_hint()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let view = self.view.as_widget_mut();
        let node = view.layout(&mut tree.children[0], renderer, limits);
        layout::Node::with_children(node.size(), vec![node])
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn Operation,
    ) {
        if let Some(inner) = layout.children().next() {
            let view = self.view.as_widget_mut();
            view.operate(&mut tree.children[0], inner, renderer, operation);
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
        viewport: &Rectangle,
    ) {
        let cursor = tree.state.downcast_mut::<Last>().at(event, cursor);
        if let Some(at) = cursor.position()
            && matches!(event, Event::Mouse(_) | Event::Touch(_))
        {
            LAST_X.store(at.x.max(0.0).to_bits(), Ordering::Relaxed);
        }
        if let Some(inner) = layout.children().next() {
            self.view.as_widget_mut().update(
                &mut tree.children[0],
                event,
                inner,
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
        viewport: &Rectangle,
        renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        layout
            .children()
            .next()
            .map_or_else(Default::default, |inner| {
                let view = self.view.as_widget();
                view.mouse_interaction(&tree.children[0], inner, cursor, viewport, renderer)
            })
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
        if let Some(inner) = layout.children().next() {
            let view = self.view.as_widget();
            view.draw(
                &tree.children[0],
                renderer,
                theme,
                style,
                inner,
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
    ) -> Option<overlay::Element<'b, Message, iced::Theme, iced::Renderer>> {
        let inner = layout.children().next()?;
        let view = self.view.as_widget_mut();
        view.overlay(
            &mut tree.children[0],
            inner,
            renderer,
            viewport,
            translation,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_press_stays_where_it_was_made() {
        let end = mouse::Cursor::Available(Point::new(300.0, 5.0));
        let moved = |x| {
            Event::Mouse(mouse::Event::CursorMoved {
                position: Point::new(x, 5.0),
            })
        };
        let press = Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left));
        let x = |c: mouse::Cursor| c.position().map(|p| p.x);
        let mut last = Last::default();
        // Before any movement there is only what iced says.
        assert_eq!(x(last.at(&press, end)), Some(300.0));
        // Three events that iced handles as one bundle.
        assert_eq!(x(last.at(&moved(50.0), end)), Some(50.0));
        assert_eq!(x(last.at(&press, end)), Some(50.0));
        assert_eq!(x(last.at(&moved(300.0), end)), Some(300.0));
        // A menu lies over the view: the press is not for it.
        assert_eq!(x(last.at(&press, mouse::Cursor::Unavailable)), None);
        let left = Event::Mouse(mouse::Event::CursorLeft);
        assert_eq!(x(last.at(&left, mouse::Cursor::Unavailable)), None);
        assert!(last.0.is_none());
    }
}
