//! Where screens may stand: they touch along an edge, never overlap, and none
//! is left alone. The placing is in logical pixels and pure; below it is the
//! picture they are dragged in.

use crate::rows::Value;
use iced::{
    Event, Point, Rectangle, Renderer, Size, Theme, mouse, touch,
    widget::canvas,
};
use nexus_ui::Ui;

/// Two screens must share at least this much edge for the pointer to cross.
pub const MIN_SHARED: i32 = 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Self { x, y, w, h }
    }

    pub fn right(self) -> i32 {
        self.x + self.w
    }

    pub fn bottom(self) -> i32 {
        self.y + self.h
    }

    pub fn moved(self, dx: i32, dy: i32) -> Self {
        Self {
            x: self.x + dx,
            y: self.y + dy,
            ..self
        }
    }

    pub fn overlaps(self, o: Self) -> bool {
        self.x < o.right() && o.x < self.right() && self.y < o.bottom() && o.y < self.bottom()
    }

    /// Side by side or one above the other, with enough edge in common.
    pub fn touches(self, o: Self) -> bool {
        let shared = |a: i32, al: i32, b: i32, bl: i32| {
            (a + al).min(b + bl) - a.max(b) >= MIN_SHARED.min(al).min(bl)
        };
        ((self.right() == o.x || o.right() == self.x) && shared(self.y, self.h, o.y, o.h))
            || ((self.bottom() == o.y || o.bottom() == self.y) && shared(self.x, self.w, o.x, o.w))
    }
}

/// Which screens can be reached from the first by crossing edges.
fn reached(rects: &[Rect], from: usize) -> Vec<bool> {
    let mut seen = vec![false; rects.len()];
    if from >= rects.len() {
        return seen;
    }
    let mut next = vec![from];
    seen[from] = true;
    while let Some(a) = next.pop() {
        for b in 0..rects.len() {
            if !seen[b] && rects[a].touches(rects[b]) {
                seen[b] = true;
                next.push(b);
            }
        }
    }
    seen
}

/// The shift that brings `group` against `fixed`, nearest to where it is, among
/// those `allowed`. `group` keeps its shape.
fn attach(
    fixed: &[Rect],
    group: &[Rect],
    allowed: impl Fn(i32, i32) -> bool,
) -> Option<(i32, i32)> {
    let mut best: Option<(i64, i32, i32)> = None;
    let mut try_at = |dx: i32, dy: i32| {
        let far = i64::from(dx).pow(2) + i64::from(dy).pow(2);
        if best.is_none_or(|b| (far, dy, dx) < (b.0, b.2, b.1))
            && allowed(dx, dy)
            && !group
                .iter()
                .any(|g| fixed.iter().any(|f| g.moved(dx, dy).overlaps(*f)))
        {
            best = Some((far, dx, dy));
        }
    };
    for m in group {
        for a in fixed {
            let along_x = MIN_SHARED.min(m.w).min(a.w);
            let along_y = MIN_SHARED.min(m.h).min(a.h);
            // Beside `a`: left and right are fixed, the height is free.
            let (low, high) = (a.y - m.bottom() + along_y, a.bottom() - m.y - along_y);
            // Stopping places: where it wants to be, the ends, and beside
            // every other screen's edges.
            let mut free = vec![0, low, high];
            for p in fixed {
                for g in group {
                    free.extend([
                        p.y - g.bottom(),
                        p.bottom() - g.y,
                        p.y - g.y,
                        p.bottom() - g.bottom(),
                    ]);
                }
            }
            for dx in [a.x - m.right(), a.right() - m.x] {
                for &dy in &free {
                    try_at(dx, dy.clamp(low, high));
                }
            }
            // Above or below.
            let (low, high) = (a.x - m.right() + along_x, a.right() - m.x - along_x);
            let mut free = vec![0, low, high];
            for p in fixed {
                for g in group {
                    free.extend([
                        p.x - g.right(),
                        p.right() - g.x,
                        p.x - g.x,
                        p.right() - g.right(),
                    ]);
                }
            }
            for dy in [a.y - m.bottom(), a.bottom() - m.y] {
                for &dx in &free {
                    try_at(dx.clamp(low, high), dy);
                }
            }
        }
    }
    best.map(|(_, dx, dy)| (dx, dy))
}

/// Make the arrangement lawful, moving `anchor` least of all: every screen
/// that overlaps or is cut off joins the others at the nearest place.
fn join(rects: &mut [Rect], anchor: usize) {
    if anchor >= rects.len() {
        return;
    }
    let mut placed = vec![anchor];
    let mut left: Vec<usize> = (0..rects.len()).filter(|i| *i != anchor).collect();
    while !left.is_empty() {
        // Whichever needs the shortest way comes next.
        let fixed: Vec<Rect> = placed.iter().map(|i| rects[*i]).collect();
        let Some((at, (dx, dy))) = left
            .iter()
            .enumerate()
            .filter_map(|(n, &i)| {
                let lawful = !fixed.iter().any(|f| f.overlaps(rects[i]))
                    && fixed.iter().any(|f| f.touches(rects[i]));
                let shift = if lawful {
                    Some((0, 0))
                } else {
                    attach(&fixed, &[rects[i]], |_, _| true)
                };
                Some((n, shift?))
            })
            .min_by_key(|(_, (dx, dy))| i64::from(*dx).pow(2) + i64::from(*dy).pow(2))
        else {
            return;
        };
        let i = left.remove(at);
        rects[i] = rects[i].moved(dx, dy);
        placed.push(i);
    }
}

/// The top left of everything at 0, 0.
fn normalise(rects: &mut [Rect]) {
    let x = rects.iter().map(|r| r.x).min().unwrap_or(0);
    let y = rects.iter().map(|r| r.y).min().unwrap_or(0);
    for r in rects {
        *r = r.moved(-x, -y);
    }
}

/// Screen `moved` was let go: it goes to the nearest allowed place. The others
/// move only if it was what held them together.
pub fn settle(rects: &[Rect], moved: usize) -> Vec<Rect> {
    let mut all = rects.to_vec();
    if moved < all.len() && all.len() > 1 {
        let others: Vec<Rect> = (0..all.len())
            .filter(|i| *i != moved)
            .map(|i| all[i])
            .collect();
        let me = all[moved];
        let lawful = !others.iter().any(|o| o.overlaps(me)) && others.iter().any(|o| o.touches(me));
        if !lawful && let Some((dx, dy)) = attach(&others, &[me], |_, _| true) {
            all[moved] = me.moved(dx, dy);
        }
        let first = usize::from(moved == 0);
        join(&mut all, first);
    }
    normalise(&mut all);
    all
}

/// After sizes changed: everything lawful again, `keep` staying put.
pub fn tidy(rects: &[Rect], keep: usize) -> Vec<Rect> {
    let mut all = rects.to_vec();
    join(&mut all, keep);
    normalise(&mut all);
    all
}

/// An arrow key: `by` pixels that way, sliding along the neighbour. Where that
/// is not allowed it jumps to the next place that lies that way.
pub fn nudge(rects: &[Rect], moved: usize, by: (i32, i32)) -> Vec<Rect> {
    let Some(&me) = rects.get(moved) else {
        return rects.to_vec();
    };
    let mut wanted = rects.to_vec();
    wanted[moved] = me.moved(by.0, by.1);
    if !lawful_already(&wanted) {
        let others: Vec<Rect> = (0..rects.len())
            .filter(|i| *i != moved)
            .map(|i| rects[i])
            .collect();
        let ahead =
            |dx: i32, dy: i32| i64::from(dx) * i64::from(by.0) + i64::from(dy) * i64::from(by.1);
        let level = |dx: i32, dy: i32| if by.0 == 0 { dx == 0 } else { dy == 0 };
        // Straight across if there is room there.
        let jump = attach(&others, &[me], |dx, dy| ahead(dx, dy) > 0 && level(dx, dy))
            .or_else(|| attach(&others, &[me], |dx, dy| ahead(dx, dy) > 0));
        wanted[moved] = jump.map_or(me, |(dx, dy)| me.moved(dx, dy));
    }
    settle(&wanted, moved)
}

/// Nothing overlaps and nobody is alone.
fn lawful_already(rects: &[Rect]) -> bool {
    let apart = rects
        .iter()
        .enumerate()
        .all(|(i, a)| rects[i + 1..].iter().all(|b| !a.overlaps(*b)));
    apart && reached(rects, 0).iter().all(|r| *r)
}

/// A line the dragged screen is held to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Guide {
    Upright(i32),
    Level(i32),
}

/// While dragging: free, but held softly to edges, ends and middles that are
/// within `within` pixels.
pub fn snap(others: &[Rect], r: Rect, within: i32) -> (Rect, Vec<Guide>) {
    let held = |at: i32, length: i32, spans: &[(i32, i32)]| {
        spans
            .iter()
            .flat_map(|&(o, l)| {
                [
                    (o - length, o),
                    (o + l, o + l),
                    (o, o),
                    (o + l - length, o + l),
                    (o + (l - length) / 2, o + l / 2),
                ]
            })
            .filter(|(to, _)| (to - at).abs() <= within)
            .min_by_key(|(to, _)| (to - at).abs())
    };
    let across: Vec<(i32, i32)> = others.iter().map(|o| (o.x, o.w)).collect();
    let down: Vec<(i32, i32)> = others.iter().map(|o| (o.y, o.h)).collect();
    let mut out = r;
    let mut guides = Vec::new();
    if let Some((x, line)) = held(r.x, r.w, &across) {
        out.x = x;
        guides.push(Guide::Upright(line));
    }
    if let Some((y, line)) = held(r.y, r.h, &down) {
        out.y = y;
        guides.push(Guide::Level(line));
    }
    (out, guides)
}

/// The picture of the screens, which can be dragged about.
pub struct Picture<'a, M> {
    pub screens: &'a [crate::rows::Screen],
    pub selected: usize,
    pub ui: Ui,
    pub act: Box<dyn Fn(Value) -> M + 'a>,
}

/// The height of the picture.
pub const HEIGHT: f32 = 300.0;
/// How near, in picture points, an edge takes hold.
const HOLD: f32 = 9.0;

#[derive(Debug)]
pub struct Held {
    screen: usize,
    /// Where the screen stood when taken, and the pointer.
    from: Rect,
    start: Point,
    to: Rect,
    guides: Vec<Guide>,
    finger: Option<touch::Finger>,
}

/// Picture points for a logical pixel, and where logical 0, 0 is. It does not
/// change while a screen is held, and leaves room for a whole screen on every
/// side, so that one can be taken anywhere without leaving the box.
fn view(screens: &[Rect], size: Size) -> (f32, Point) {
    let left = screens.iter().map(|r| r.x).min().unwrap_or(0);
    let top = screens.iter().map(|r| r.y).min().unwrap_or(0);
    let right = screens.iter().map(|r| r.right()).max().unwrap_or(1);
    let bottom = screens.iter().map(|r| r.bottom()).max().unwrap_or(1);
    let wide = screens.iter().map(|r| r.w).max().unwrap_or(1);
    let high = screens.iter().map(|r| r.h).max().unwrap_or(1);
    let scale = (size.width / (right - left + 2 * wide).max(1) as f32)
        .min(size.height / (bottom - top + 2 * high).max(1) as f32);
    let origin = Point::new(
        size.width / 2.0 - (left + right) as f32 / 2.0 * scale,
        size.height / 2.0 - (top + bottom) as f32 / 2.0 * scale,
    );
    (scale, origin)
}

/// `r` moved back into a picture of `size`.
fn within(r: Rect, scale: f32, origin: Point, size: Size) -> Rect {
    let held = |at: i32, length: i32, origin: f32, size: f32| {
        let low = (-origin / scale).ceil() as i32;
        let high = ((size - origin) / scale).floor() as i32 - length;
        at.clamp(low, high.max(low))
    };
    Rect {
        x: held(r.x, r.w, origin.x, size.width),
        y: held(r.y, r.h, origin.y, size.height),
        ..r
    }
}

impl<M> Picture<'_, M> {
    fn rects(&self) -> Vec<Rect> {
        self.screens
            .iter()
            .map(|s| Rect::new(s.x, s.y, s.w, s.h))
            .collect()
    }
}

impl<M> canvas::Program<M> for Picture<'_, M> {
    type State = Option<Held>;

    fn update(
        &self,
        held: &mut Self::State,
        event: &Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<canvas::Action<M>> {
        let rects = self.rects();
        let (scale, origin) = view(&rects, bounds.size());
        let local = |p: Point| Point::new(p.x - bounds.x, p.y - bounds.y);
        let (pressed, moved, released, finger) = match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                (cursor.position().map(local), None, false, None)
            }
            Event::Mouse(mouse::Event::CursorMoved { position }) => {
                (None, Some(local(*position)), false, None)
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                (None, None, true, None)
            }
            Event::Touch(touch::Event::FingerPressed { id, position }) => {
                (Some(local(*position)), None, false, Some(*id))
            }
            Event::Touch(touch::Event::FingerMoved { id, position }) => {
                (None, Some(local(*position)), false, Some(*id))
            }
            Event::Touch(
                touch::Event::FingerLifted { id, .. } | touch::Event::FingerLost { id, .. },
            ) => (None, None, true, Some(*id)),
            _ => return None,
        };
        if let Some(at) = pressed {
            let logical = Point::new((at.x - origin.x) / scale, (at.y - origin.y) / scale);
            let screen = rects.iter().position(|r| {
                logical.x >= r.x as f32
                    && logical.x < r.right() as f32
                    && logical.y >= r.y as f32
                    && logical.y < r.bottom() as f32
            })?;
            *held = Some(Held {
                screen,
                from: rects[screen],
                start: at,
                to: rects[screen],
                guides: Vec::new(),
                finger,
            });
            return Some(canvas::Action::publish((self.act)(Value::Pick(screen))).and_capture());
        }
        let h = held.as_mut().filter(|h| h.finger == finger)?;
        if let Some(at) = moved {
            let free = h.from.moved(
                ((at.x - h.start.x) / scale).round() as i32,
                ((at.y - h.start.y) / scale).round() as i32,
            );
            let others: Vec<Rect> = (0..rects.len())
                .filter(|i| *i != h.screen)
                .map(|i| rects[i])
                .collect();
            let (to, guides) = snap(&others, free, (HOLD / scale) as i32);
            // The picture of its wallpaper is not cut at the box's edge: the
            // screen itself stays inside.
            (h.to, h.guides) = (within(to, scale, origin, bounds.size()), guides);
            return Some(canvas::Action::request_redraw().and_capture());
        }
        if released {
            let h = held.take()?;
            // A click only chooses.
            let far = (h.to.x - h.from.x).abs().max((h.to.y - h.from.y).abs());
            return Some(if far as f32 * scale > 3.0 {
                canvas::Action::publish((self.act)(Value::Dropped(h.screen, h.to.x, h.to.y)))
                    .and_capture()
            } else {
                canvas::Action::request_redraw().and_capture()
            });
        }
        None
    }

    fn draw(
        &self,
        held: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let ui = self.ui;
        let rects = self.rects();
        let (scale, origin) = view(&rects, bounds.size());
        let at = |x: i32, y: i32| {
            Point::new(origin.x + x as f32 * scale, origin.y + y as f32 * scale)
        };
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        // The whole picture each time: the renderer repaints only what the shapes
        // cover, and a guide that went must be painted over.
        frame.fill_rectangle(
            Point::ORIGIN,
            bounds.size(),
            iced::Color::from_rgba8(0, 0, 0, 0.004),
        );
        // The one held is drawn last, over the others.
        let lifted = held.as_ref().map(|h| h.screen);
        let order = (0..rects.len())
            .filter(|i| Some(*i) != lifted)
            .chain(lifted);
        for i in order {
            let r = match held {
                Some(h) if h.screen == i => h.to,
                _ => rects[i],
            };
            let screen = &self.screens[i];
            let corner = at(r.x, r.y);
            let size = Size::new(r.w as f32 * scale, r.h as f32 * scale);
            let chosen = i == self.selected;
            let body = canvas::Path::rounded_rectangle(
                Point::new(corner.x + 1.0, corner.y + 1.0),
                Size::new((size.width - 2.0).max(1.0), (size.height - 2.0).max(1.0)),
                6.0.into(),
            );
            let (fill, ink) = if chosen {
                (ui.accent(), ui.on_accent())
            } else {
                (ui.line(), ui.ink())
            };
            frame.fill(&body, fill);
            // A label below, and a bit of its wallpaper above it.
            let label = 22.0_f32.min(size.height / 2.0);
            if let Some(picture) = &screen.picture {
                let room = Rectangle::new(
                    Point::new(corner.x + 5.0, corner.y + 5.0),
                    Size::new(size.width - 10.0, size.height - label - 7.0),
                );
                if room.width > 4.0 && room.height > 4.0 {
                    frame.draw_image(room, picture);
                }
            }
            // From its left: what is centred is not placed right by this renderer.
            frame.fill_text(canvas::Text {
                content: format!("{} {}", i + 1, screen.name),
                font: nexus_ui::ui_font(),
                position: Point::new(corner.x + 8.0, corner.y + size.height - label + 2.0),
                color: ink,
                size: 13.0.into(),
                ..canvas::Text::default()
            });
        }
        if let Some(h) = held {
            for guide in &h.guides {
                let (from, to) = match *guide {
                    Guide::Upright(x) => {
                        let x = at(x, 0).x;
                        (Point::new(x, 0.0), Point::new(x, bounds.height))
                    }
                    Guide::Level(y) => {
                        let y = at(0, y).y;
                        (Point::new(0.0, y), Point::new(bounds.width, y))
                    }
                };
                // A thin box, not a stroke: a straight stroke has no width to
                // the renderer and is left behind when it goes.
                frame.fill_rectangle(
                    from,
                    Size::new((to.x - from.x).max(1.0), (to.y - from.y).max(1.0)),
                    ui.accent(),
                );
            }
        }
        vec![frame.into_geometry()]
    }

    fn mouse_interaction(
        &self,
        held: &Self::State,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> mouse::Interaction {
        if held.is_some() {
            mouse::Interaction::Grabbing
        } else if cursor.is_over(bounds) {
            mouse::Interaction::Grab
        } else {
            mouse::Interaction::None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lawful(rects: &[Rect]) {
        assert!(lawful_already(rects), "overlap or left alone: {rects:?}");
    }

    /// Numbers that look random and are the same every run.
    struct Dice(u64);

    impl Dice {
        fn between(&mut self, low: i32, high: i32) -> i32 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            low + (self.0 % (high - low + 1) as u64) as i32
        }

        fn screen(&mut self) -> Rect {
            let sizes = [
                (1920, 1080),
                (1536, 864),
                (960, 540),
                (1080, 1920),
                (1280, 800),
            ];
            let (w, h) = sizes[self.between(0, 4) as usize];
            Rect::new(self.between(-4000, 4000), self.between(-3000, 3000), w, h)
        }
    }

    #[test]
    fn whatever_is_dropped_they_touch_and_never_overlap() {
        let mut dice = Dice(0x9e37_79b9_7f4a_7c15);
        for round in 0..2000 {
            let n = 2 + round % 3;
            let rects: Vec<Rect> = (0..n).map(|_| dice.screen()).collect();
            let start = tidy(&rects, 0);
            lawful(&start);
            let moved = round % n;
            let mut dragged = start.clone();
            dragged[moved] = dragged[moved].moved(
                dice.between(-3000, 3000),
                dice.between(-2000, 2000),
            );
            lawful(&settle(&dragged, moved));
            lawful(&nudge(&start, moved, (10, 0)));
            lawful(&nudge(&start, moved, (0, -1)));
        }
    }

    #[test]
    fn the_nearest_place_wins() {
        let mut dice = Dice(42);
        let base = Rect::new(0, 0, 400, 300);
        for _ in 0..200 {
            let me = Rect::new(dice.between(-600, 600), dice.between(-500, 500), 200, 240);
            let got = attach(&[base], &[me], |_, _| true).map(|(x, y)| x * x + y * y);
            // Every lawful place, one by one.
            let mut best = i32::MAX;
            for x in -200..=400 {
                for y in -240..=300 {
                    let there = Rect::new(x, y, 200, 240);
                    if there.touches(base) && !there.overlaps(base) {
                        best = best.min((x - me.x).pow(2) + (y - me.y).pow(2));
                    }
                }
            }
            assert_eq!(got, Some(best), "{me:?}");
        }
    }

    #[test]
    fn a_television_goes_to_any_side_at_any_height() {
        let laptop = Rect::new(0, 0, 1536, 864);
        let tv = |x, y| Rect::new(x, y, 1920, 1080);
        // Left of it and lower: stays at that height, against the edge.
        assert_eq!(
            settle(&[laptop, tv(-2000, 300)], 1),
            [Rect::new(1920, 0, 1536, 864), tv(0, 300)]
        );
        // Above, a little to the right.
        assert_eq!(
            settle(&[laptop, tv(200, -1300)], 1),
            [Rect::new(0, 1080, 1536, 864), tv(200, 0)]
        );
        // Corner to corner keeps enough edge for the pointer.
        let corner = settle(&[laptop, tv(1600, 900)], 1);
        lawful(&corner);
        assert_eq!(corner[1], tv(1536, 864 - MIN_SHARED));
    }

    #[test]
    fn taking_the_middle_one_away_leaves_nobody_alone() {
        let row = [
            Rect::new(0, 0, 800, 600),
            Rect::new(800, 0, 800, 600),
            Rect::new(1600, 0, 800, 600),
        ];
        let mut dragged = row;
        dragged[1] = row[1].moved(0, 900);
        lawful(&settle(&dragged, 1));
    }

    #[test]
    fn arrows_slide_along_and_then_go_round() {
        let two = [Rect::new(0, 0, 800, 600), Rect::new(800, 0, 800, 600)];
        assert_eq!(nudge(&two, 1, (0, 10))[1], Rect::new(800, 10, 800, 600));
        assert_eq!(nudge(&two, 1, (0, 1))[1], Rect::new(800, 1, 800, 600));
        // Into the neighbour: on to the other side of it.
        assert_eq!(
            nudge(&two, 1, (-10, 0)),
            [Rect::new(800, 0, 800, 600), Rect::new(0, 0, 800, 600)]
        );
    }

    #[test]
    fn a_held_screen_stays_in_the_box_and_still_reaches_every_side() {
        let two = [Rect::new(0, 0, 1920, 1080), Rect::new(1920, 0, 1280, 800)];
        let size = Size::new(500.0, HEIGHT);
        let (scale, origin) = view(&two, size);
        for far in [(-90_000, 0), (90_000, 0), (0, -90_000), (0, 90_000)] {
            let held = within(two[1].moved(far.0, far.1), scale, origin, size);
            let x = origin.x + held.x as f32 * scale;
            let y = origin.y + held.y as f32 * scale;
            assert!(x >= -0.5 && x + held.w as f32 * scale <= size.width + 0.5);
            assert!(y >= -0.5 && y + held.h as f32 * scale <= size.height + 0.5);
        }
        // Above, below, left and right of the first all fit.
        for there in [(0, -800), (0, 1080), (-1280, 0), (1920, 0)] {
            let r = Rect::new(there.0, there.1, 1280, 800);
            assert_eq!(within(r, scale, origin, size), r);
        }
    }

    #[test]
    fn near_an_edge_or_a_middle_it_is_held() {
        let base = [Rect::new(0, 0, 1000, 600)];
        let (r, guides) = snap(&base, Rect::new(1010, 95, 800, 400), 20);
        assert_eq!(r, Rect::new(1000, 100, 800, 400), "middles");
        assert_eq!(guides, [Guide::Upright(1000), Guide::Level(300)]);
        let (r, guides) = snap(&base, Rect::new(1300, 800, 800, 400), 20);
        assert_eq!((r.x, r.y, guides.len()), (1300, 800, 0));
    }
}
