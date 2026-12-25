//! Smooth scrolling for a whole window.
//!
//! [`glide`] goes around the view of a window. A notch of a mouse wheel is one
//! jump of sixty pixels; this hands it to the widgets below as small steps over
//! the next frames, quick at first and slowing, always adding up to the same
//! way. Touchpad movement passes straight through and coasts after a flick.
//! Nothing is drawn once it has come to rest.
//!
//! A widget that means something else by the wheel (a zoom, another computer's
//! screen) goes inside [`raw_wheel`]; one that counts another number of pixels
//! to a notch inside [`wheel_step`]. A widget of our own may say the same from
//! its `operate`: `operation.custom(None, bounds, &mut Notch(None))`.

use iced::{
    Element, Event, Length, Point, Rectangle, Size, Vector,
    advanced::{
        Clipboard, Layout, Shell, Widget, layout, mouse, overlay, renderer,
        widget::{Id, Operation, Tree, tree},
    },
    keyboard,
    mouse::ScrollDelta,
    time::Instant,
    window,
};
use std::{any::Any, time::Duration};

/// Pixels to a notch, as iced's scrollables count them.
const LINE: f32 = 60.0;
/// How long a notch takes to arrive.
const EASE: f32 = 0.15;
/// A touchpad that says nothing for this long has been let go.
const LIFTED: Duration = Duration::from_millis(45);
/// Slower than this, in pixels a second, nothing coasts.
const FLICK: f32 = 240.0;
const FASTEST: f32 = 6000.0;
/// How fast coasting slows down, and where it stops.
const DRAG: f32 = 4.0;
const REST: f32 = 40.0;

/// How many pixels a notch is over some area; `None` leaves the wheel as it is.
pub struct Notch(pub Option<f32>);

/// Put around the whole view of a window, inside [`crate::steady`].
pub fn glide<'a, Message: 'a>(
    view: impl Into<Element<'a, Message>>,
    reduce_motion: bool,
) -> Element<'a, Message> {
    Element::new(Glide {
        view: view.into(),
        off: reduce_motion,
    })
}

/// The wheel reaches `content` as the mouse sends it.
pub fn raw_wheel<'a, Message: 'a>(
    content: impl Into<Element<'a, Message>>,
) -> Element<'a, Message> {
    Element::new(Marked {
        content: content.into(),
        notch: None,
    })
}

/// A notch over `content` glides `pixels` far.
pub fn wheel_step<'a, Message: 'a>(
    pixels: f32,
    content: impl Into<Element<'a, Message>>,
) -> Element<'a, Message> {
    Element::new(Marked {
        content: content.into(),
        notch: Some(pixels),
    })
}

/// A way being travelled with ease out: cubic, so it starts at once.
#[derive(Debug, Default)]
struct Ease {
    total: Vector,
    sent: Vector,
    from: Option<Instant>,
}

impl Ease {
    fn moving(&self) -> bool {
        self.from.is_some()
    }

    /// More to go, added to what is left.
    fn push(&mut self, by: Vector, now: Instant) {
        let left = self.total - self.sent;
        // Turning the other way drops what was left of the old way.
        let keep = |left: f32, by: f32| if left * by < 0.0 { 0.0 } else { left };
        self.total = Vector::new(keep(left.x, by.x) + by.x, keep(left.y, by.y) + by.y);
        self.sent = Vector::ZERO;
        self.from = Some(now);
    }

    fn step(&mut self, now: Instant) -> Vector {
        let Some(from) = self.from else {
            return Vector::ZERO;
        };
        // The first frame is already a little way along.
        let t = (now.saturating_duration_since(from).as_secs_f32() + 0.016) / EASE;
        let done = 1.0 - (1.0 - t.min(1.0)).powi(3);
        let mut at = self.total * done;
        let left = self.total - at;
        if t >= 1.0 || left.x.abs().max(left.y.abs()) < 0.75 {
            at = self.total;
            self.from = None;
        }
        let step = at - self.sent;
        self.sent = at;
        step
    }
}

/// The speed of a touchpad and the coasting after it.
#[derive(Debug, Default)]
struct Coast {
    /// Pixels a second, up and down.
    speed: f32,
    /// When the fingers last moved.
    moved: Option<Instant>,
    /// When the coasting was last moved on.
    at: Option<Instant>,
}

impl Coast {
    fn pan(&mut self, y: f32, now: Instant) {
        let since = self
            .moved
            .map(|m| now.saturating_duration_since(m).as_secs_f32());
        self.speed = match since {
            Some(dt) if dt < 0.1 => 0.6 * (y / dt.max(0.008)) + 0.4 * self.speed,
            _ => 0.0,
        };
        self.moved = Some(now);
        self.at = None;
    }

    fn waiting(&self) -> bool {
        self.moved.is_some() && self.speed.abs() > FLICK
    }

    fn step(&mut self, now: Instant) -> f32 {
        let Some(moved) = self.moved else { return 0.0 };
        if !self.waiting() {
            self.stop();
            return 0.0;
        }
        if now.saturating_duration_since(moved) < LIFTED {
            return 0.0;
        }
        let dt = self
            .at
            .map_or(0.016, |at| now.saturating_duration_since(at).as_secs_f32())
            .min(0.05);
        self.at = Some(now);
        self.speed = self.speed.clamp(-FASTEST, FASTEST) * (-DRAG * dt).exp();
        let y = self.speed * dt;
        if self.speed.abs() < REST {
            self.stop();
        }
        y
    }

    fn stop(&mut self) {
        *self = Self::default();
    }
}

#[derive(Default)]
struct State {
    ease: Ease,
    coast: Coast,
    keys: keyboard::Modifiers,
    /// The moment already handed on.
    last_frame: Option<Instant>,
}

impl State {
    fn stop(&mut self) {
        self.ease = Ease::default();
        self.coast.stop();
    }

    fn moving(&self) -> bool {
        self.ease.moving() || self.coast.waiting()
    }

    /// What to hand on at this frame, once for each moment.
    fn frame(&mut self, now: Instant) -> Vector {
        if self.last_frame.replace(now) == Some(now) {
            return Vector::ZERO;
        }
        self.ease.step(now) + Vector::new(0.0, self.coast.step(now))
    }
}

/// Finds the marked area under the pointer.
struct Find {
    at: Point,
    notch: Option<Option<f32>>,
}

impl Operation for Find {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
        operate(self);
    }

    fn custom(&mut self, _: Option<&Id>, bounds: Rectangle, state: &mut dyn Any) {
        if let Some(Notch(notch)) = state.downcast_ref::<Notch>()
            && bounds.contains(self.at)
        {
            self.notch = Some(*notch);
        }
    }
}

struct Glide<'a, Message> {
    view: Element<'a, Message>,
    off: bool,
}

impl<Message> Glide<'_, Message> {
    fn notch(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        at: Point,
    ) -> Option<f32> {
        let mut find = Find { at, notch: None };
        self.view
            .as_widget_mut()
            .operate(tree, layout, renderer, &mut find);
        find.notch.unwrap_or(Some(LINE))
    }
}

impl<Message> Widget<Message, iced::Theme, iced::Renderer> for Glide<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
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
        let Some(inner) = layout.children().next() else {
            return;
        };
        let state = tree.state.downcast_mut::<State>();
        let child = &mut tree.children[0];
        let mut step = Vector::ZERO;
        match event {
            Event::Keyboard(keyboard::Event::ModifiersChanged(keys)) => state.keys = *keys,
            Event::Mouse(mouse::Event::ButtonPressed(_) | mouse::Event::CursorLeft)
            | Event::Window(window::Event::Unfocused) => state.stop(),
            Event::Mouse(mouse::Event::WheelScrolled { delta }) => {
                // With Ctrl the wheel zooms, one notch at a time.
                let plain = !self.off && !state.keys.control() && !state.keys.logo();
                let notch = cursor
                    .position()
                    .filter(|_| plain)
                    .and_then(|at| self.notch(child, inner, renderer, at));
                let now = Instant::now();
                match (notch, *delta) {
                    (Some(notch), ScrollDelta::Lines { x, y }) => {
                        state.coast.stop();
                        state.ease.push(Vector::new(x, y) * notch, now);
                        // The widgets below get it in steps instead.
                        shell.request_redraw();
                        shell.capture_event();
                        return;
                    }
                    (Some(_), ScrollDelta::Pixels { y, .. }) => {
                        state.ease = Ease::default();
                        state.coast.pan(y, now);
                        if state.coast.waiting() {
                            shell.request_redraw();
                        }
                    }
                    (None, _) => state.stop(),
                }
            }
            Event::Window(window::Event::RedrawRequested(now)) if state.moving() => {
                step = state.frame(*now);
                if state.moving() {
                    shell.request_redraw();
                }
            }
            _ => {}
        }
        let view = self.view.as_widget_mut();
        if step != Vector::ZERO {
            let wheel = Event::Mouse(mouse::Event::WheelScrolled {
                delta: ScrollDelta::Pixels {
                    x: step.x,
                    y: step.y,
                },
            });
            let mut messages = Vec::new();
            let mut own = Shell::new(&mut messages);
            view.update(
                child, &wheel, inner, cursor, renderer, clipboard, &mut own, viewport,
            );
            shell.merge(own, |m| m);
        }
        view.update(
            child, event, inner, cursor, renderer, clipboard, shell, viewport,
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

/// Says what the wheel means over `content`, and is otherwise not there.
struct Marked<'a, Message> {
    content: Element<'a, Message>,
    notch: Option<f32>,
}

impl<Message> Widget<Message, iced::Theme, iced::Renderer> for Marked<'_, Message> {
    fn tag(&self) -> tree::Tag {
        self.content.as_widget().tag()
    }

    fn state(&self) -> tree::State {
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
        operation.custom(None, layout.bounds(), &mut Notch(self.notch));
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
        shell: &mut Shell<'_, Message>,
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
    ) -> Option<overlay::Element<'b, Message, iced::Theme, iced::Renderer>> {
        self.content
            .as_widget_mut()
            .overlay(tree, layout, renderer, viewport, translation)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FRAME: Duration = Duration::from_millis(16);

    /// Run until it rests; the way gone and the frames it took.
    fn run(state: &mut State, from: Instant) -> (Vector, u32) {
        let (mut way, mut frames) = (Vector::ZERO, 0);
        while state.moving() {
            way += state.frame(from + FRAME * frames);
            frames += 1;
            assert!(frames < 600, "never rests");
        }
        (way, frames)
    }

    #[test]
    fn a_notch_arrives_in_small_steps_and_no_further() {
        let now = Instant::now();
        let mut state = State::default();
        state.ease.push(Vector::new(0.0, -60.0), now);
        let first = state.frame(now);
        assert!(first.y < -8.0 && first.y > -30.0, "{first:?}");
        let (rest, frames) = run(&mut state, now + FRAME);
        assert!((first.y + rest.y + 60.0).abs() < 0.001);
        assert!((5..=10).contains(&frames), "{frames}");
    }

    #[test]
    fn notches_add_up_while_the_wheel_turns() {
        let now = Instant::now();
        let mut state = State::default();
        let mut way = Vector::ZERO;
        for i in 0..5 {
            let at = now + Duration::from_millis(40) * i;
            state.ease.push(Vector::new(0.0, 60.0), at);
            way = way + state.frame(at) + state.frame(at + FRAME);
        }
        way += run(&mut state, now + Duration::from_millis(200)).0;
        assert!((way.y - 300.0).abs() < 0.001, "{way:?}");
    }

    #[test]
    fn the_same_frame_is_not_handed_on_twice() {
        let now = Instant::now();
        let mut state = State::default();
        state.ease.push(Vector::new(0.0, 60.0), now);
        assert!(state.frame(now).y > 0.0);
        assert_eq!(state.frame(now), Vector::ZERO);
    }

    #[test]
    fn a_flick_coasts_and_comes_to_rest_but_slow_fingers_do_not() {
        let now = Instant::now();
        let mut state = State::default();
        for i in 0..6 {
            state.coast.pan(-24.0, now + FRAME * i);
        }
        // The fingers may still be down.
        assert_eq!(state.frame(now + FRAME * 5), Vector::ZERO);
        let (way, _) = run(&mut state, now + Duration::from_millis(160));
        assert!(way.y < -100.0, "{way:?}");

        let mut state = State::default();
        for i in 0..6 {
            state.coast.pan(-2.0, now + FRAME * i);
        }
        assert!(!state.moving());
    }
}
