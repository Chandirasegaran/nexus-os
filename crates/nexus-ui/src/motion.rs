//! Playing one row of the motion table on a real clock.

use iced::{
    Color, Element, Event, Length, Rectangle, Size, Vector,
    advanced::{
        Clipboard, Layout, Renderer as _, Shell, Widget, layout, mouse, overlay, renderer,
        widget::{Operation, Tree},
    },
};
use nexus_motion::{EASE, Policy, Spec};
use std::time::Instant;

/// The policy a user's settings ask for. `NEXUS_MOTION` wins, as in the
/// window manager.
pub fn policy(reduce: bool) -> Policy {
    std::env::var("NEXUS_MOTION")
        .ok()
        .and_then(|v| Policy::parse(&v))
        .unwrap_or(if reduce {
            Policy::FadesOnly
        } else {
            Policy::Full
        })
}

#[derive(Debug, Clone, Copy)]
pub struct Appear {
    from: Instant,
    spec: Spec,
}

impl Appear {
    pub fn new(spec: Spec, policy: Policy) -> Self {
        Self::at(Instant::now(), spec, policy)
    }

    /// One that began at `from`.
    pub fn at(from: Instant, spec: Spec, policy: Policy) -> Self {
        Self {
            from,
            spec: policy.apply(spec),
        }
    }

    /// 0 at the start, 1 once there.
    pub fn progress(&self) -> f32 {
        if self.spec.duration.is_zero() {
            return 1.0;
        }
        let t = self.from.elapsed().as_secs_f64() / self.spec.duration.as_secs_f64();
        if t >= 1.0 { 1.0 } else { EASE.solve(t) as f32 }
    }

    pub fn done(&self) -> bool {
        self.done_at(Instant::now())
    }

    pub fn done_at(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.from) >= self.spec.duration
    }

    /// How far below its place the thing still is.
    pub fn rise(&self) -> f32 {
        self.spec.rise as f32 * (1.0 - self.progress())
    }

    pub fn alpha(&self) -> f32 {
        if self.spec.fade { self.progress() } else { 1.0 }
    }
}

/// `content` on its way in: `rise` pixels low and under a veil of `veil` at
/// `progress` 0, in its place and clear at 1. It takes clicks and keys all the
/// time. Keep it around the content when nothing moves too, or the widgets
/// inside lose what they hold.
pub fn arrive<'a, M: 'a>(
    content: impl Into<Element<'a, M>>,
    progress: f32,
    rise: f32,
    veil: Color,
    radius: f32,
) -> Element<'a, M> {
    Element::new(Arrive {
        content: content.into(),
        left: (1.0 - progress).clamp(0.0, 1.0),
        rise,
        veil,
        radius,
    })
}

struct Arrive<'a, M> {
    content: Element<'a, M>,
    /// How much of the way is still to go.
    left: f32,
    rise: f32,
    veil: Color,
    radius: f32,
}

impl<M> Widget<M, iced::Theme, iced::Renderer> for Arrive<'_, M> {
    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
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
        let view = self.content.as_widget_mut();
        let node = view.layout(&mut tree.children[0], renderer, limits);
        let size = node.size();
        let node = node.translate(Vector::new(0.0, (self.rise * self.left).round()));
        layout::Node::with_children(size, vec![node])
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn Operation,
    ) {
        if let Some(inner) = layout.children().next() {
            let view = self.content.as_widget_mut();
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
        shell: &mut Shell<'_, M>,
        viewport: &Rectangle,
    ) {
        if let Some(inner) = layout.children().next() {
            self.content.as_widget_mut().update(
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
                let view = self.content.as_widget();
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
        let Some(inner) = layout.children().next() else {
            return;
        };
        let view = self.content.as_widget();
        view.draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            inner,
            cursor,
            viewport,
        );
        if self.left > 0.0 {
            let bounds = inner.bounds();
            renderer.with_layer(bounds, |renderer| {
                renderer.fill_quad(
                    renderer::Quad {
                        bounds,
                        border: iced::Border {
                            radius: self.radius.into(),
                            ..iced::Border::default()
                        },
                        ..renderer::Quad::default()
                    },
                    self.veil.scale_alpha(self.left),
                );
            });
        }
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &iced::Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, M, iced::Theme, iced::Renderer>> {
        let inner = layout.children().next()?;
        let view = self.content.as_widget_mut();
        view.overlay(
            &mut tree.children[0],
            inner,
            renderer,
            viewport,
            translation,
        )
    }
}
