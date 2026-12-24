//! The next hours: a value, its line, the weather and the time of each. A
//! click on an hour shows its sky.

use super::{
    Clock,
    icon::{self, Inks},
};
use crate::{
    app::Msg,
    hours::Point as Hour,
    view::{FADE, HOUR_WIDTH},
};
use iced::{
    Color, Event, Pixels, Point, Rectangle, Renderer, Size, Theme, alignment, mouse,
    time::Instant,
    widget::{
        canvas::{self, Action, Frame, Geometry, Path, Stroke},
        text,
    },
};

pub const HEIGHT: f32 = 152.0;
const LOWEST: f32 = 78.0;
const RISE: f32 = 44.0;

pub struct Chart {
    pub hours: Vec<Hour>,
    pub selected: usize,
    pub since: Instant,
    pub still: bool,
    pub inks: Inks,
    pub ink: Color,
    pub mute: Color,
    pub accent: Color,
    pub hover: Color,
}

#[derive(Default)]
pub struct State {
    clock: Clock,
    over: Option<usize>,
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

fn write(frame: &mut Frame, content: &str, at: Point, size: f32, color: Color) {
    frame.fill_text(canvas::Text {
        content: content.to_owned(),
        position: at,
        color,
        size: Pixels(size),
        font: nexus_ui::ui_font(),
        align_x: text::Alignment::Center,
        align_y: alignment::Vertical::Center,
        ..canvas::Text::default()
    });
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
            _ => state.clock.tick(event, !self.still),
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
        let mut frame = Frame::new(renderer, bounds.size());
        let column = |frame: &mut Frame, i: usize, color: Color| {
            let area = Path::rounded_rectangle(
                Point::new(i as f32 * HOUR_WIDTH + 2.0, 0.0),
                Size::new(HOUR_WIDTH - 4.0, HEIGHT),
                8.0.into(),
            );
            frame.fill(&area, color);
        };
        column(&mut frame, self.selected, self.hover);
        if let Some(i) = self.at(bounds, cursor).filter(|i| *i != self.selected) {
            column(&mut frame, i, self.hover.scale_alpha(0.5));
        }
        self.line(&mut frame);
        let time = state.clock.seconds(self.still);
        for (i, h) in self.hours.iter().enumerate() {
            let x = middle(i);
            write(&mut frame, &h.label, Point::new(x, 16.0), 13.0, self.ink);
            icon::paint(
                &mut frame,
                (Point::new(x, 106.0), 30.0),
                (icon::kind(h.code), h.day),
                (time + i as f32 * 0.37, self.still),
                self.inks,
            );
            write(&mut frame, &h.time, Point::new(x, 138.0), 12.0, self.mute);
        }
        vec![frame.into_geometry()]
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
