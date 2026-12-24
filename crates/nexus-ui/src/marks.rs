//! Where the control with the keyboard is, so that a menu opened by a key can
//! appear at it. A control with a focus ring is put inside [`focus`];
//! [`find`] then asks the widgets where it lies, scrolling included.

use iced::{
    Element, Event, Length, Rectangle, Size, Task, Vector,
    advanced::{
        Clipboard, Layout, Shell, Widget, layout, mouse, overlay, renderer,
        widget::{
            Id, Operation, Tree,
            operation::{self, Outcome, Scrollable},
        },
    },
    window,
};
use std::any::Any;

/// What a widget tells [`find`] about itself. Widgets of their own send it
/// with `Operation::custom` and the place of what has the keyboard.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Mark {
    Focus,
    /// What follows is in this window.
    Window(window::Id),
    /// What follows lies over the window, as a menu does, and does not count.
    Over,
}

/// The place of the focused control of window `id`, as seen on the screen.
pub fn find(id: window::Id) -> Task<Option<Rectangle>> {
    iced::advanced::widget::operate(Find {
        id,
        here: false,
        offset: Vector::ZERO,
        scrolled: None,
        found: None,
    })
}

struct Find {
    id: window::Id,
    /// Inside the wanted window.
    here: bool,
    /// How far what is being walked has been scrolled.
    offset: Vector,
    scrolled: Option<Vector>,
    found: Option<Rectangle>,
}

impl Operation<Option<Rectangle>> for Find {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation<Option<Rectangle>>)) {
        let before = self.offset;
        if let Some(by) = self.scrolled.take() {
            self.offset += by;
        }
        operate(self);
        self.offset = before;
    }

    fn scrollable(
        &mut self,
        _: Option<&Id>,
        _: Rectangle,
        _: Rectangle,
        translation: Vector,
        _: &mut dyn Scrollable,
    ) {
        self.scrolled = Some(translation);
    }

    fn custom(&mut self, _: Option<&Id>, bounds: Rectangle, state: &mut dyn Any) {
        match state.downcast_ref::<Mark>() {
            Some(Mark::Window(id)) => self.here = *id == self.id,
            Some(Mark::Over) => self.here = false,
            Some(Mark::Focus) if self.here => self.found = Some(bounds - self.offset),
            _ => {}
        }
    }

    fn finish(&self) -> operation::Outcome<Option<Rectangle>> {
        Outcome::Some(self.found)
    }
}

/// `content`, which has the keyboard.
pub fn focus<'a, M: 'a>(content: impl Into<Element<'a, M>>) -> Element<'a, M> {
    mark(Mark::Focus, content)
}

/// `content` with a note for [`find`]; it looks and works as before.
pub fn mark<'a, M: 'a>(mark: Mark, content: impl Into<Element<'a, M>>) -> Element<'a, M> {
    Element::new(Marked {
        mark,
        content: content.into(),
    })
}

struct Marked<'a, M> {
    mark: Mark,
    content: Element<'a, M>,
}

// The tree below is the content's own, so that wrapping or unwrapping a
// control as the keyboard moves keeps what it holds.
impl<M> Widget<M, iced::Theme, iced::Renderer> for Marked<'_, M> {
    fn tag(&self) -> iced::advanced::widget::tree::Tag {
        self.content.as_widget().tag()
    }

    fn state(&self) -> iced::advanced::widget::tree::State {
        self.content.as_widget().state()
    }

    fn children(&self) -> Vec<Tree> {
        self.content.as_widget().children()
    }

    fn diff(&self, tree: &mut Tree) {
        self.content.as_widget().diff(tree);
    }

    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn size_hint(&self) -> Size<Length> {
        self.content.as_widget().size_hint()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.content.as_widget_mut().layout(tree, renderer, limits)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn Operation,
    ) {
        let mut mark = self.mark;
        operation.custom(None, layout.bounds(), &mut mark);
        self.content
            .as_widget_mut()
            .operate(tree, layout, renderer, operation);
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &iced::Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, M>,
        viewport: &Rectangle,
    ) {
        self.content.as_widget_mut().update(
            tree, event, layout, cursor, renderer, clipboard, shell, viewport,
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
        self.content
            .as_widget()
            .mouse_interaction(tree, layout, cursor, viewport, renderer)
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
        self.content
            .as_widget()
            .draw(tree, renderer, theme, style, layout, cursor, viewport);
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &iced::Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, M, iced::Theme, iced::Renderer>> {
        self.content
            .as_widget_mut()
            .overlay(tree, layout, renderer, viewport, translation)
    }
}
