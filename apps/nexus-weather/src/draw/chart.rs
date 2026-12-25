//! The next hours: the line of a value and the weather of each. A click on an
//! hour shows its sky. The words lie over it as widgets.

use super::icon::{self, Inks};
use crate::{
    app::Msg,
    hours::Point as Hour,
    view::{FADE, HOUR_WIDTH},
};
use iced::{
    Color, Event, Point, Rectangle, Renderer, Size, Theme, mouse,
    time::Instant,
    widget::canvas::{self, Action, Frame, Geometry, Path, Stroke},
    window,
};
use std::{cell::RefCell, time::Duration};

pub const HEIGHT: f32 = 152.0;
const LOWEST: f32 = 78.0;
const RISE: f32 = 44.0;

pub struct Chart {
    pub hours: Vec<Hour>,
    pub selected: usize,
    pub since: Instant,
    pub still: bool,
    pub inks: Inks,
    pub accent: Color,
    pub hover: Color,
}

#[derive(Default)]
pub struct State {
    over: Option<usize>,
    /// What was painted last, and from what.
    cache: canvas::Cache,
    of: RefCell<String>,
}

impl Chart {
    fn at(&self, bounds: Rectangle, cursor: mouse::Cursor) -> Option<usize> {
        let p = cursor.position_in(bounds)?;
        let i = (p.x / HOUR_WIDTH) as usize;
        (i < self.hours.len()).then_some(i)
    }

    /// How far the line has risen into place.
    fn drawn(&self) -> f32 {
        if self.still {
            return 1.0;
        }
        let t = (self.since.elapsed().as_secs_f32() / FADE.as_secs_f32()).min(1.0);
        t * (2.0 - t)
    }

    fn line(&self, frame: &mut Frame) {
        let share = self.drawn();
        let points: Vec<Point> = self
            .hours
            .iter()
            .enumerate()
            .map(|(i, h)| Point::new(middle(i), LOWEST - h.height * RISE * share))
            .collect();
        let (Some(first), Some(last)) = (points.first(), points.last()) else {
            return;
        };
        let trace = |b: &mut canvas::path::Builder| {
            for p in &points[1..] {
                b.line_to(*p);
            }
        };
        let area = Path::new(|b| {
            b.move_to(Point::new(first.x, LOWEST + 6.0));
            b.line_to(*first);
            trace(b);
            b.line_to(Point::new(last.x, LOWEST + 6.0));
            b.close();
        });
        frame.fill(&area, self.accent.scale_alpha(0.16));
        let line = Path::new(|b| {
            b.move_to(*first);
            trace(b);
        });
        let stroke = Stroke::default().with_color(self.accent).with_width(2.0);
        frame.stroke(&line, stroke);
        if let Some(p) = points.get(self.selected) {
            frame.fill(&Path::circle(*p, 4.5), self.accent);
        }
    }
}

fn middle(i: usize) -> f32 {
    (i as f32 + 0.5) * HOUR_WIDTH
}

impl canvas::Program<Msg> for Chart {
    type State = State;

    fn update(
        &self,
        state: &mut State,
        event: &Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<Action<Msg>> {
        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                let i = self.at(bounds, cursor)?;
                Some(Action::publish(Msg::Hour(Some(i))).and_capture())
            }
            Event::Mouse(mouse::Event::CursorMoved { .. } | mouse::Event::CursorLeft) => {
                let over = self.at(bounds, cursor);
                let changed = over != state.over;
                state.over = over;
                changed.then(Action::request_redraw)
            }
            // While the line rises into place.
            Event::Window(window::Event::RedrawRequested(now))
                if !self.still && self.since.elapsed() < FADE =>
            {
                Some(Action::request_redraw_at(*now + Duration::from_millis(40)))
            }
            _ => None,
        }
    }

    fn draw(
        &self,
        state: &State,
        renderer: &Renderer,
        _: &Theme,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let over = self.at(bounds, cursor).filter(|i| *i != self.selected);
        // Painted again only when this differs, so that the moving sky above
        // does not have the whole chart drawn with every frame.
        let of = format!(
            "{:?}",
            (
                self.hours
                    .iter()
                    .map(|h| (h.code, h.day, h.height.to_bits()))
                    .collect::<Vec<_>>(),
                (self.selected, over, self.drawn().to_bits()),
                (self.accent, self.hover, self.inks),
            )
        );
        if *state.of.borrow() != of {
            state.cache.clear();
            state.of.replace(of);
        }
        let paint = |frame: &mut Frame| {
            super::whole(frame);
            let column = |frame: &mut Frame, i: usize, color: Color| {
                let area = Path::rounded_rectangle(
                    Point::new(i as f32 * HOUR_WIDTH + 2.0, 0.0),
                    Size::new(HOUR_WIDTH - 4.0, HEIGHT),
                    8.0.into(),
                );
                frame.fill(&area, color);
            };
            column(frame, self.selected, self.hover);
            if let Some(i) = over {
                column(frame, i, self.hover.scale_alpha(0.5));
            }
            self.line(frame);
            for (i, h) in self.hours.iter().enumerate() {
                icon::paint(
                    frame,
                    (Point::new(middle(i), 106.0), 30.0),
                    (icon::kind(h.code), h.day),
                    self.inks,
                );
            }
        };
        vec![state.cache.draw(renderer, bounds.size(), paint)]
    }

    fn mouse_interaction(
        &self,
        _: &State,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> mouse::Interaction {
        match self.at(bounds, cursor) {
            Some(_) => mouse::Interaction::Pointer,
            None => mouse::Interaction::default(),
        }
    }
}
