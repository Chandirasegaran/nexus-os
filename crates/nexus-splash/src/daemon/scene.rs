//! What is on the screen at one moment, as a list of rectangles with their
//! contents. A buffer is only repainted where a rectangle's contents changed.

use super::text::Fonts;
use crate::colours::{Colours, Rgb};
use crate::mark;
use std::hash::{DefaultHasher, Hash, Hasher};
use tiny_skia::{FillRule, PathBuilder, Pixmap, Transform};

/// A line of live text that replaces the one before: the old one leaves
/// upwards, the new one rises into its place.
#[derive(Default)]
pub struct Line {
    old: String,
    new: String,
    since: f64,
    moving: bool,
}

const SWAP: f64 = 0.26;

impl Line {
    /// `calm`: the same message with a new number, swapped without motion.
    pub fn set(&mut self, text: &str, now: f64, calm: bool) {
        if self.new == text {
            return;
        }
        let old = std::mem::replace(&mut self.new, text.to_string());
        if !calm {
            self.old = old;
            self.since = now;
            self.moving = true;
        }
    }

    pub fn moving(&self, now: f64) -> bool {
        self.moving && now - self.since < SWAP
    }

    pub fn text(&self) -> &str {
        &self.new
    }
}

#[derive(Default)]
pub struct Prompt {
    pub label: String,
    /// Typed characters; `shown` is what to show instead of dots.
    pub dots: usize,
    pub shown: Option<String>,
    pub status: String,
    pub layout: String,
    /// When the last wrong password was found.
    pub shake: Option<f64>,
}

const SHAKE: f64 = 0.45;

pub struct Scene {
    pub colours: Colours,
    pub ring: f64,
    pub mark_alpha: f64,
    pub title: Option<(String, f64)>,
    pub line: Line,
    pub words_alpha: f64,
    pub prompt: Option<Prompt>,
    pub details: Option<Vec<String>>,
}

impl Scene {
    pub fn new(colours: Colours) -> Self {
        Self {
            colours,
            ring: 0.0,
            mark_alpha: 1.0,
            title: None,
            line: Line::default(),
            words_alpha: 1.0,
            prompt: None,
            details: None,
        }
    }

    /// Something in the scene itself is in motion (the ring is the caller's).
    pub fn moving(&self, now: f64) -> bool {
        self.line.moving(now)
            || self
                .prompt
                .as_ref()
                .is_some_and(|p| p.shake.is_some_and(|s| now - s < SHAKE))
    }
}

/// Positions in quarter pixels, alphas in 1/255: what is equal here looks
/// equal.
#[derive(Debug, Hash, Clone)]
pub enum Op {
    Mark {
        ring: u16,
        alpha: u8,
    },
    Text {
        text: String,
        size: i32,
        weight: u16,
        colour: (u8, u8, u8),
        alpha: u8,
        x: i32,
        y: i32,
        left: bool,
    },
    Disc {
        x: i32,
        y: i32,
        r: i32,
        colour: (u8, u8, u8),
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
}

pub struct Item {
    pub id: u8,
    pub rect: Rect,
    pub ops: Vec<Op>,
}

impl Item {
    pub fn key(&self, colours: &Colours) -> u64 {
        let mut h = DefaultHasher::new();
        self.ops.hash(&mut h);
        colours.to_conf().hash(&mut h);
        h.finish()
    }
}

fn q(v: f64) -> i32 {
    (v * 4.0).round() as i32
}

fn a(v: f64) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}

fn rgb(c: Rgb) -> (u8, u8, u8) {
    (c.0, c.1, c.2)
}

/// The rectangles of a screen of `w` by `h` pixels at time `now`.
pub fn items(scene: &Scene, w: u32, h: u32, now: f64) -> Vec<Item> {
    let s = f64::from(mark::scale_for(h));
    let (cx, cy) = (
        i32::try_from(w / 2).unwrap_or(0),
        i32::try_from(h / 2).unwrap_or(0),
    );
    let px = |v: f64| (v * s).round() as i32;
    let size = mark::SIZE * mark::scale_for(h);
    let mut out = Vec::new();
    let mut add = |id: u8, rect: Rect, ops: Vec<Op>| out.push(Item { id, rect, ops });

    // Where the compositor expects it: the picture's corner rounded down.
    add(
        0,
        Rect {
            x: (i32::try_from(w).unwrap_or(0) - size as i32) / 2,
            y: (i32::try_from(h).unwrap_or(0) - size as i32) / 2,
            w: size,
            h: size,
        },
        vec![Op::Mark {
            ring: (scene.ring.clamp(0.0, 1.0) * 4000.0).round() as u16,
            alpha: a(scene.mark_alpha),
        }],
    );

    let full = w.min((960.0 * s) as u32);
    let band = |top: f64, height: f64| Rect {
        x: cx - full as i32 / 2,
        y: cy + px(top),
        w: full,
        h: px(height) as u32,
    };
    let mid = f64::from(full) / 2.0;
    // `base` is the baseline below the centre of the screen, `top` the band's.
    let text = |text: &str,
                size: f64,
                weight: u16,
                colour: Rgb,
                alpha: f64,
                base: f64,
                top: f64,
                dx: f64| Op::Text {
        text: text.to_string(),
        size: q(size * s),
        weight,
        colour: rgb(colour),
        alpha: a(alpha),
        x: q(mid + dx * s),
        y: q((base - top) * s),
        left: false,
    };
    let c = &scene.colours;

    if let Some(prompt) = &scene.prompt {
        let dx = prompt.shake.map_or(0.0, |since| {
            let t = ((now - since) / SHAKE).clamp(0.0, 1.0);
            (t * std::f64::consts::PI * 6.0).sin() * 14.0 * (1.0 - t)
        });
        add(
            1,
            band(126.0, 34.0),
            vec![text(
                &prompt.label,
                18.0,
                500,
                c.ring,
                1.0,
                151.0,
                126.0,
                dx,
            )],
        );
        let mut ops = Vec::new();
        if let Some(shown) = &prompt.shown {
            ops.push(text(shown, 20.0, 400, c.ring, 1.0, 186.0, 162.0, dx));
        } else {
            let n = prompt.dots.min(32);
            for i in 0..n {
                let x = mid
                    + (f64::from(u32::try_from(i).unwrap_or(0)) * 18.0 - (n as f64 - 1.0) * 9.0
                        + dx)
                        * s;
                ops.push(Op::Disc {
                    x: q(x),
                    y: q(18.0 * s),
                    r: q(5.0 * s),
                    colour: rgb(c.accent),
                });
            }
        }
        add(2, band(162.0, 36.0), ops);
        add(
            3,
            band(198.0, 34.0),
            vec![text(
                &prompt.status,
                17.0,
                500,
                c.ring,
                1.0,
                221.0,
                198.0,
                0.0,
            )],
        );
        add(
            4,
            band(232.0, 30.0),
            vec![text(
                &prompt.layout,
                14.0,
                400,
                c.soft(),
                1.0,
                252.0,
                232.0,
                0.0,
            )],
        );
        return out;
    }

    if let Some((title, alpha)) = &scene.title {
        add(
            1,
            band(128.0, 60.0),
            vec![text(
                title,
                36.0,
                600,
                c.ring,
                *alpha * scene.words_alpha,
                172.0,
                128.0,
                0.0,
            )],
        );
        let line = &scene.line;
        let u = if line.moving {
            ((now - line.since) / SWAP).clamp(0.0, 1.0)
        } else {
            1.0
        };
        let rise = 1.0 - (1.0 - ((u - 0.4) / 0.6).clamp(0.0, 1.0)).powi(3);
        let leave = (u / 0.4).clamp(0.0, 1.0);
        let mut ops = Vec::new();
        if u < 0.4 && !line.old.is_empty() {
            ops.push(text(
                &line.old,
                26.0,
                400,
                c.soft(),
                (1.0 - leave) * scene.words_alpha,
                218.0 - 8.0 * leave,
                188.0,
                0.0,
            ));
        }
        if !line.new.is_empty() {
            ops.push(text(
                &line.new,
                26.0,
                400,
                c.soft(),
                rise * scene.words_alpha,
                218.0 + 10.0 * (1.0 - rise),
                188.0,
                0.0,
            ));
        }
        add(2, band(188.0, 48.0), ops);
    }
    if let Some(details) = &scene.details {
        let top = 250.0;
        let height = (f64::from(h) / 2.0 / s - top - 8.0).max(40.0);
        let ops = details
            .iter()
            .take((height / 18.0) as usize)
            .enumerate()
            .map(|(i, l)| Op::Text {
                text: l.clone(),
                size: q(13.0 * s),
                weight: 400,
                colour: rgb(c.soft()),
                alpha: a(1.0),
                x: q(mid - 260.0 * s),
                y: q((14.0 + 18.0 * i as f64) * s),
                left: true,
            })
            .collect();
        add(5, band(top, height), ops);
    }
    out
}

/// The picture of one rectangle.
pub fn render(item: &Item, colours: &Colours, fonts: &Fonts) -> Option<Pixmap> {
    let mut p = Pixmap::new(item.rect.w.max(1), item.rect.h.max(1))?;
    let bg = colours.background;
    p.fill(tiny_skia::Color::from_rgba8(bg.0, bg.1, bg.2, 255));
    let px = |v: i32| v as f32 / 4.0;
    for op in &item.ops {
        match op {
            Op::Mark { ring, alpha } => mark::draw(
                &mut p,
                (0.0, 0.0),
                item.rect.w as f32,
                f32::from(*ring) / 4000.0,
                colours,
                f32::from(*alpha) / 255.0,
            ),
            Op::Text {
                text,
                size,
                weight,
                colour,
                alpha,
                x,
                y,
                left,
            } => fonts.draw(
                &mut p,
                text,
                px(*size),
                f32::from(*weight),
                Rgb(colour.0, colour.1, colour.2),
                f32::from(*alpha) / 255.0,
                px(*x),
                px(*y),
                *left,
            ),
            Op::Disc { x, y, r, colour } => {
                if let Some(path) = PathBuilder::from_circle(px(*x), px(*y), px(*r)) {
                    p.fill_path(
                        &path,
                        &mark::paint(Rgb(colour.0, colour.1, colour.2), 1.0),
                        FillRule::Winding,
                        Transform::identity(),
                        None,
                    );
                }
            }
        }
    }
    Some(p)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rectangles_never_overlap() {
        let mut scene = Scene::new(Colours::default());
        let check = |scene: &Scene| {
            for (w, h) in [(1024, 768), (1280, 800), (1920, 1080), (3840, 2160)] {
                let all = items(scene, w, h, 0.0);
                for (i, x) in all.iter().enumerate() {
                    for y in &all[i + 1..] {
                        let (p, r) = (x.rect, y.rect);
                        let apart = p.x + p.w as i32 <= r.x
                            || r.x + r.w as i32 <= p.x
                            || p.y + p.h as i32 <= r.y
                            || r.y + r.h as i32 <= p.y;
                        assert!(apart, "{w}x{h}: {} and {}", x.id, y.id);
                    }
                }
            }
        };
        scene.prompt = Some(Prompt::default());
        check(&scene);
        scene.prompt = None;
        scene.title = Some(("Shutting down".into(), 1.0));
        scene.details = Some(vec!["a".into()]);
        check(&scene);
    }
}
