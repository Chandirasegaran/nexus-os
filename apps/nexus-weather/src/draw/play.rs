//! Plays the animated SVG pictures of the weather.
//!
//! The pictures in `pictures/` are ordinary SVG files that move in any browser.
//! Of the animation elements this knows what they use: `animate` for a number,
//! and `animateTransform` that moves or turns, both without end. A file is
//! taken apart once; a frame puts the values of its moment in and paints that.

use super::icon::Kind;
use iced::widget::image::Handle;
use resvg::{
    tiny_skia::{Pixmap, Transform},
    usvg::{Options, Tree},
};
use roxmltree::{Document, Node};
use std::fmt::Write;

fn source(kind: Kind, day: bool) -> &'static str {
    match (kind, day) {
        (Kind::Clear, true) => include_str!("../../pictures/clear-day.svg"),
        (Kind::Clear, false) => include_str!("../../pictures/clear-night.svg"),
        (Kind::Partly, true) => include_str!("../../pictures/partly-day.svg"),
        (Kind::Partly, false) => include_str!("../../pictures/partly-night.svg"),
        (Kind::Cloud, _) => include_str!("../../pictures/cloud.svg"),
        (Kind::Fog, _) => include_str!("../../pictures/fog.svg"),
        (Kind::Drizzle, _) => include_str!("../../pictures/drizzle.svg"),
        (Kind::Rain, _) => include_str!("../../pictures/rain.svg"),
        (Kind::Snow, _) => include_str!("../../pictures/snow.svg"),
        (Kind::Storm, _) => include_str!("../../pictures/storm.svg"),
    }
}

struct Motion {
    attribute: String,
    /// `translate` or `rotate`; empty for a plain number.
    how: String,
    values: Vec<Vec<f32>>,
    times: Vec<f32>,
    /// The curve between each two values; none is a straight line.
    curves: Vec<[f32; 4]>,
    length: f32,
    begin: f32,
}

fn numbers(text: &str) -> Vec<f32> {
    text.split([' ', ',']).filter_map(|n| n.parse().ok()).collect()
}

fn seconds(text: &str) -> Option<f32> {
    text.trim().strip_suffix('s')?.parse().ok()
}

/// How far along at the share `x` of the time, on the curve `c` from 0,0 to 1,1.
fn eased(c: [f32; 4], x: f32) -> f32 {
    let at = |a: f32, b: f32, s: f32| {
        let r = 1.0 - s;
        3.0 * r * r * s * a + 3.0 * r * s * s * b + s * s * s
    };
    let (mut low, mut high) = (0.0, 1.0);
    for _ in 0..14 {
        let half = (low + high) / 2.0;
        if at(c[0], c[2], half) < x {
            low = half;
        } else {
            high = half;
        }
    }
    at(c[1], c[3], (low + high) / 2.0)
}

impl Motion {
    fn read(node: Node<'_, '_>) -> Option<Self> {
        let how = match node.tag_name().name() {
            "animate" => "",
            "animateTransform" => node.attribute("type")?,
            _ => return None,
        };
        let list = |name| node.attribute(name).map(|v| v.split(';').map(numbers));
        let values: Vec<_> = list("values")?.collect();
        let steps = values.len().checked_sub(1).filter(|s| *s > 0)?;
        let times = match list("keyTimes") {
            Some(times) => times.filter_map(|t| t.first().copied()).collect(),
            None => (0..=steps).map(|i| i as f32 / steps as f32).collect::<Vec<_>>(),
        };
        let curves: Vec<[f32; 4]> = match list("keySplines") {
            Some(curves) => curves.filter_map(|c| c.try_into().ok()).collect(),
            None => Vec::new(),
        };
        let fits = times.len() == values.len() && (curves.is_empty() || curves.len() == steps);
        let length = seconds(node.attribute("dur")?).filter(|l| *l > 0.0)?;
        fits.then_some(Self {
            attribute: node.attribute("attributeName")?.to_owned(),
            how: how.to_owned(),
            values,
            times,
            curves,
            length,
            begin: node.attribute("begin").and_then(seconds).unwrap_or(0.0),
        })
    }

    /// The attribute as it is after `t` seconds.
    fn write(&self, t: f32, out: &mut String) {
        let share = ((t - self.begin) / self.length).rem_euclid(1.0);
        let last = self.times.len() - 2;
        let i = self.times[1..].iter().position(|to| share < *to).unwrap_or(last).min(last);
        let span = (self.times[i + 1] - self.times[i]).max(1e-6);
        let mut part = ((share - self.times[i]) / span).clamp(0.0, 1.0);
        if let Some(curve) = self.curves.get(i) {
            part = eased(*curve, part);
        }
        let _ = write!(out, " {}=\"", self.attribute);
        if !self.how.is_empty() {
            let _ = write!(out, "{}(", self.how);
        }
        for (a, b) in self.values[i].iter().zip(&self.values[i + 1]) {
            let _ = write!(out, "{:.3} ", a + (b - a) * part);
        }
        out.push_str(if self.how.is_empty() { "\"" } else { ")\"" });
    }
}

/// One picture, ready to play.
pub struct Film {
    /// The file in pieces; after each piece go the values of its motions.
    pieces: Vec<(String, Vec<Motion>)>,
}

impl Film {
    pub fn new(kind: Kind, day: bool) -> Self {
        // Our own files, which the tests read too.
        Self::parse(source(kind, day)).unwrap_or(Self { pieces: Vec::new() })
    }

    fn parse(text: &str) -> Option<Self> {
        let doc = Document::parse(text).ok()?;
        // Where to put values in (just after an element's name), and which
        // parts of the text to leave out.
        let mut moving: Vec<(usize, Vec<Motion>)> = Vec::new();
        let mut gone = Vec::new();
        for node in doc.descendants().filter(Node::is_element) {
            let mut own = Vec::new();
            for child in node.children().filter(|c| c.tag_name().name().starts_with("animate")) {
                own.push(Motion::read(child)?);
                gone.push(child.range());
            }
            if !own.is_empty() {
                moving.push((node.range().start + 1 + node.tag_name().name().len(), own));
            }
        }
        let mut cuts: Vec<(usize, usize, Vec<Motion>)> =
            moving.into_iter().map(|(at, own)| (at, at, own)).collect();
        cuts.extend(gone.into_iter().map(|r| (r.start, r.end, Vec::new())));
        cuts.sort_by_key(|c| c.0);
        let mut pieces = Vec::new();
        let mut from = 0;
        for (start, end, own) in cuts {
            pieces.push((text.get(from..start)?.to_owned(), own));
            from = end;
        }
        pieces.push((text.get(from..)?.to_owned(), Vec::new()));
        Some(Self { pieces })
    }

    fn text(&self, t: f32) -> String {
        let mut out = String::with_capacity(4096);
        for (piece, motions) in &self.pieces {
            out.push_str(piece);
            for m in motions {
                m.write(t, &mut out);
            }
        }
        out
    }

    fn pixels(&self, t: f32, side: u32) -> Option<Pixmap> {
        let tree = Tree::from_str(&self.text(t), &Options::default()).ok()?;
        let mut map = Pixmap::new(side, side)?;
        let k = side as f32 / tree.size().width();
        resvg::render(&tree, Transform::from_scale(k, k), &mut map.as_mut());
        Some(map)
    }

    /// The picture after `t` seconds, `side` pixels wide and high.
    pub fn frame(&self, t: f32, side: u32) -> Option<Handle> {
        let map = self.pixels(t, side)?;
        let mut data = Vec::with_capacity(map.data().len());
        for p in map.pixels() {
            let c = p.demultiply();
            data.extend_from_slice(&[c.red(), c.green(), c.blue(), c.alpha()]);
        }
        Some(Handle::from_rgba(side, side, data))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [Kind; 8] = [
        Kind::Clear,
        Kind::Partly,
        Kind::Cloud,
        Kind::Fog,
        Kind::Drizzle,
        Kind::Rain,
        Kind::Snow,
        Kind::Storm,
    ];

    #[test]
    fn every_picture_plays_and_stays_in_its_square() {
        for (kind, day) in ALL.into_iter().flat_map(|k| [(k, true), (k, false)]) {
            let film = Film::parse(source(kind, day)).expect("a file we wrote");
            assert!(film.pieces.iter().any(|p| !p.1.is_empty()), "{kind:?} stands still");
            assert!(!film.text(0.3).contains("animate"), "{kind:?}");
            let first = film.pixels(0.0, 96).expect("a picture");
            let mut moved = false;
            for step in 0..24 {
                let next = film.pixels(step as f32 * 0.31, 96).expect("a picture");
                moved |= next.data() != first.data();
                for i in 0..96 {
                    for (x, y) in [(i, 0), (i, 95), (0, i), (95, i)] {
                        let edge = next.pixel(x, y).map_or(0, |p| p.alpha());
                        assert!(edge < 40, "{kind:?} {day} is cut at {x},{y}: {edge}");
                    }
                }
            }
            assert!(moved, "{kind:?} does not move");
        }
    }

    #[test]
    fn values_follow_their_times_and_begin_over() {
        let film = Film::parse(
            r#"<svg><g><animate attributeName="opacity" values="0;1;0" keyTimes="0;0.25;1" dur="4s"/></g></svg>"#,
        )
        .expect("a picture");
        let at = |t| film.text(t);
        assert!(at(0.5).contains(r#"<g opacity="0.500 ">"#), "{}", at(0.5));
        assert!(at(1.0).contains("1.000"));
        assert!(at(2.5).contains("0.500"));
        assert_eq!(at(4.5), at(0.5));
        assert!((eased([0.45, 0.0, 0.55, 1.0], 0.5) - 0.5).abs() < 0.001);
        assert!(eased([0.45, 0.0, 0.55, 1.0], 0.2) < 0.15);
    }
}
