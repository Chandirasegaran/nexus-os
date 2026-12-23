//! A clear widget over the window that counts the frames drawn, for tests.

use iced::advanced::{Widget, layout, renderer, widget::Tree};
use iced::{Element, Length, Rectangle, Size, mouse};
use std::sync::{
    OnceLock,
    atomic::{AtomicU64, Ordering},
};
use std::time::Instant;

static DRAWS: AtomicU64 = AtomicU64::new(0);
static START: OnceLock<Instant> = OnceLock::new();
static FIRST: OnceLock<u64> = OnceLock::new();

pub fn start() {
    let _ = START.set(Instant::now());
}

pub fn draws() -> u64 {
    DRAWS.load(Ordering::Relaxed)
}

/// From the start of the program to its first frame.
pub fn first_draw_ms() -> Option<u64> {
    FIRST.get().copied()
}

pub struct Probe;

impl<M> Widget<M, iced::Theme, iced::Renderer> for Probe {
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

    fn draw(
        &self,
        _: &Tree,
        _: &mut iced::Renderer,
        _: &iced::Theme,
        _: &renderer::Style,
        _: layout::Layout<'_>,
        _: mouse::Cursor,
        _: &Rectangle,
    ) {
        DRAWS.fetch_add(1, Ordering::Relaxed);
        if let Some(s) = START.get() {
            FIRST.get_or_init(|| s.elapsed().as_millis() as u64);
        }
    }
}

impl<'a, M: 'a> From<Probe> for Element<'a, M> {
    fn from(p: Probe) -> Self {
        Element::new(p)
    }
}
