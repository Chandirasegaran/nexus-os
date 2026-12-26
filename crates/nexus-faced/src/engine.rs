//! One attempt to know a face, and learning one. Both take pictures in pairs,
//! lamp on and off, and only accept what [`frame::live`] accepts.

use crate::{
    Frame, Model, Stream,
    face::{Event, Hint, Verdict},
    frame,
};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// One attempt at most.
    pub attempt: Duration,
    /// Learning a face at most.
    pub enrol: Duration,
    /// Between two looks that are kept, so that they differ.
    pub gap: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            attempt: Duration::from_secs(5),
            enrol: Duration::from_secs(60),
            gap: Duration::from_millis(900),
        }
    }
}

/// Where not even the brightest tenth is lighter than this with the lamp on,
/// nothing can be judged.
const DARK: f32 = 25.0;
/// Between two pictures of a pair, a lamp that works changes at least this much
/// in the brightest tenth.
const BLINKS: f32 = 8.0;
/// Pairs without any change before the lamp is said to be off.
const STILL: u32 = 12;
/// Pairs that must be accepted, one after the other.
const NEEDED: u32 = 2;
/// Pairs with a face that is not accepted before the answer is no.
const REFUSED: u32 = 8;
/// Looks taken: straight, to one side, to the other.
pub const PLAN: [(Hint, usize); 3] = [(Hint::Straight, 5), (Hint::Left, 2), (Hint::Right, 2)];
/// Width of the face against the picture.
const SMALL: f32 = 0.22;
const LARGE: f32 = 0.6;

/// The next two pictures, the brighter one first.
fn pair(stream: &mut dyn Stream) -> std::io::Result<(Frame, Frame)> {
    let (a, b) = (stream.next_frame()?, stream.next_frame()?);
    Ok(if a.mean() >= b.mean() { (a, b) } else { (b, a) })
}

fn likeness(a: &[f32], b: &[f32]) -> f32 {
    let dot: f32 = a.iter().zip(b).map(|(a, b)| a * b).sum();
    let norm = |v: &[f32]| v.iter().map(|x| x * x).sum::<f32>().sqrt();
    let by = norm(a) * norm(b);
    if a.len() != b.len() || by.is_nan() || by <= 1e-6 || !dot.is_finite() {
        return -1.0;
    }
    dot / by
}

fn known(look: &[f32], looks: &[Vec<f32>], threshold: f32) -> bool {
    looks.iter().any(|l| likeness(l, look) >= threshold)
}

/// What an attempt ended with.
#[derive(Debug, PartialEq, Eq)]
pub struct Outcome {
    pub verdict: Verdict,
    /// A face was judged: this attempt counts as a try.
    pub judged: bool,
}

/// Look for the face kept as `looks`. `gone` says that nobody waits any more.
pub fn attempt(
    stream: std::io::Result<Box<dyn Stream>>,
    model: &dyn Model,
    looks: &[Vec<f32>],
    limits: Limits,
    gone: &dyn Fn() -> bool,
) -> Outcome {
    let end = |verdict, judged| Outcome { verdict, judged };
    let Ok(mut stream) = stream else {
        return end(Verdict::Camera, false);
    };
    let start = Instant::now();
    let (mut right, mut refused, mut dark, mut far, mut pairs) = (0, 0, 0, 0, 0u32);
    while start.elapsed() < limits.attempt && !gone() {
        let Ok((lit, unlit)) = pair(stream.as_mut()) else {
            return end(Verdict::Camera, refused > 0);
        };
        pairs += 1;
        if lit.bright() < DARK {
            dark += 1;
            right = 0;
            continue;
        }
        let faces = model.detect(&lit);
        let [found] = faces[..] else {
            right = 0;
            continue;
        };
        // Too small to judge: it costs no try.
        if found.width < lit.width as f32 * SMALL {
            far += 1;
            right = 0;
            continue;
        }
        let accepted = frame::live(&lit, &unlit, &found)
            && model
                .embed(&lit, &found)
                .is_some_and(|e| known(&e, looks, model.threshold()));
        if accepted {
            right += 1;
            if right >= NEEDED {
                return end(Verdict::Yes, true);
            }
        } else {
            right = 0;
            refused += 1;
            if refused >= REFUSED {
                return end(Verdict::No, true);
            }
        }
    }
    if refused > 0 {
        end(Verdict::No, true)
    } else if dark * 2 > pairs {
        end(Verdict::Dark, false)
    } else if far * 2 > pairs {
        end(Verdict::Far, false)
    } else {
        end(Verdict::Nobody, false)
    }
}

/// The part of the picture the set-up window shows: the middle square, small.
fn preview(frame: &Frame) -> Event {
    let side = frame.width.min(frame.height);
    let size = side.min(320);
    let (left, top) = ((frame.width - side) / 2, (frame.height - side) / 2);
    let pixels = (0..size * size)
        .map(|i| {
            let (x, y) = (left + i % size * side / size, top + i / size * side / size);
            frame.pixels[y * frame.width + x]
        })
        .collect();
    Event::Picture {
        width: size as u32,
        height: size as u32,
        pixels,
    }
}

/// Show what a camera sees and say whether it will do, until `tell` returns
/// false or `limit` is over. Nothing is learned.
pub fn show(
    stream: std::io::Result<Box<dyn Stream>>,
    model: &dyn Model,
    limit: Duration,
    tell: &mut dyn FnMut(Event) -> bool,
) -> Result<(), &'static str> {
    let mut stream = stream.map_err(|_| "camera")?;
    let start = Instant::now();
    let mut shown: Option<Instant> = None;
    let mut still = 0;
    let mut said = None;
    while start.elapsed() < limit {
        let (lit, unlit) = pair(stream.as_mut()).map_err(|_| "camera")?;
        still = if lit.bright() - unlit.bright() < BLINKS { still + 1 } else { 0 };
        if shown.is_none_or(|t| t.elapsed() >= Duration::from_millis(90)) {
            shown = Some(Instant::now());
            if !tell(preview(&lit)) {
                return Ok(());
            }
        }
        let hint = if still >= STILL {
            Hint::NoLamp
        } else if lit.bright() < DARK {
            Hint::Dark
        } else {
            match model.detect(&lit)[..] {
                [] => Hint::Straight,
                [f] if f.width < lit.width as f32 * SMALL => Hint::Closer,
                [f] if f.width > lit.width as f32 * LARGE => Hint::Back,
                [_] => Hint::Ready,
                _ => Hint::OnePerson,
            }
        };
        if said != Some(hint) {
            said = Some(hint);
            if !tell(Event::Hint(hint)) {
                return Ok(());
            }
        }
    }
    Err("time")
}

fn turned(wanted: Hint, yaw: f32) -> bool {
    match wanted {
        Hint::Left => (8.0..35.0).contains(&yaw),
        Hint::Right => (-35.0..-8.0).contains(&yaw),
        _ => yaw.abs() < 8.0,
    }
}

/// Learn a face. `before` are looks already kept, which the new ones must
/// belong to. `tell` returns false when nobody listens: then it ends with
/// nothing. The looks come back only when all were taken.
pub fn enrol(
    stream: std::io::Result<Box<dyn Stream>>,
    model: &dyn Model,
    before: &[Vec<f32>],
    limits: Limits,
    tell: &mut dyn FnMut(Event) -> bool,
) -> Result<Vec<Vec<f32>>, &'static str> {
    let mut stream = stream.map_err(|_| "camera")?;
    let start = Instant::now();
    let total: usize = PLAN.iter().map(|p| p.1).sum();
    let mut looks: Vec<Vec<f32>> = Vec::with_capacity(total);
    let mut last: Option<Instant> = None;
    let mut shown: Option<Instant> = None;
    let mut said = None;
    while looks.len() < total {
        if start.elapsed() > limits.enrol {
            return Err("time");
        }
        let (lit, unlit) = pair(stream.as_mut()).map_err(|_| "camera")?;
        if shown.is_none_or(|t| t.elapsed() >= Duration::from_millis(90)) {
            shown = Some(Instant::now());
            if !tell(preview(&lit)) {
                return Err("cancelled");
            }
        }
        let mut wanted = Hint::Straight;
        let mut had = 0;
        for (hint, count) in PLAN {
            had += count;
            if looks.len() < had {
                wanted = hint;
                break;
            }
        }
        let faces = model.detect(&lit);
        let found = match faces[..] {
            _ if lit.bright() < DARK => Err(Hint::Dark),
            [] => Err(Hint::Straight),
            [f] if f.width < lit.width as f32 * SMALL => Err(Hint::Closer),
            [f] if f.width > lit.width as f32 * LARGE => Err(Hint::Back),
            [f] => Ok(f),
            _ => Err(Hint::OnePerson),
        };
        let hint = match found {
            Err(hint) => hint,
            Ok(f) if !turned(wanted, f.yaw) => wanted,
            Ok(f) if !frame::live(&lit, &unlit, &f) => Hint::NotLive,
            Ok(_) if last.is_some_and(|t| t.elapsed() < limits.gap) => wanted,
            Ok(f) => match model.embed(&lit, &f) {
                None => wanted,
                Some(look) => {
                    // One person from the first look to the last.
                    let first = if before.is_empty() { &looks[..] } else { before };
                    if !first.is_empty() && !known(&look, first, model.threshold()) {
                        Hint::Changed
                    } else {
                        looks.push(look);
                        last = Some(Instant::now());
                        if !tell(Event::Progress((looks.len() * 100 / total) as u8)) {
                            return Err("cancelled");
                        }
                        wanted
                    }
                }
            },
        };
        if said != Some(hint) {
            said = Some(hint);
            if !tell(Event::Hint(hint)) {
                return Err("cancelled");
            }
        }
    }
    Ok(looks)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_is_like_nothing_or_a_broken_number() {
        assert!(likeness(&[1.0, 0.0], &[1.0, 0.0]) > 0.99);
        for (a, b) in [(vec![], vec![]), (vec![0.0], vec![0.0]), (vec![1.0], vec![1.0, 0.0])] {
            assert_eq!(likeness(&a, &b), -1.0);
        }
        assert_eq!(likeness(&[f32::NAN], &[1.0]), -1.0);
        assert_eq!(likeness(&[f32::INFINITY], &[1.0]), -1.0);
    }
}
