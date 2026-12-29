//! A grey picture, and whether what is in it is a face in front of the camera
//! or a picture of one. Pictures are wiped when let go and are never written.

use crate::Found;

#[derive(Clone, Default, PartialEq, Eq)]
pub struct Frame {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<u8>,
}

impl std::fmt::Debug for Frame {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Frame({}x{})", self.width, self.height)
    }
}

impl Drop for Frame {
    fn drop(&mut self) {
        self.pixels.fill(0);
        std::hint::black_box(&self.pixels);
    }
}

/// A part of the picture, in pixels; the right and lower edge not included.
type Area = (usize, usize, usize, usize);

impl Frame {
    fn area(&self, x: f32, y: f32, w: f32, h: f32) -> Area {
        let cx = |v: f32| (v.max(0.0) as usize).min(self.width);
        let cy = |v: f32| (v.max(0.0) as usize).min(self.height);
        (cx(x), cy(y), cx(x + w), cy(y + h))
    }

    /// The box of `face` grown or shrunk about its middle.
    fn scaled(&self, face: &Found, by: f32) -> Area {
        let (w, h) = (face.width * by, face.height * by);
        let (cx, cy) = (face.x + face.width / 2.0, face.y + face.height / 2.0);
        self.area(cx - w / 2.0, cy - h / 2.0, w, h)
    }

    pub fn mean(&self) -> f32 {
        let sum: u64 = self.pixels.iter().map(|p| u64::from(*p)).sum();
        sum as f32 / self.pixels.len().max(1) as f32
    }

    /// The light of the brightest tenth. A lamp lights a face and hardly the
    /// room behind it, so the middle of the whole picture says little.
    pub fn bright(&self) -> f32 {
        let mut counts = [0u64; 256];
        for p in &self.pixels {
            counts[usize::from(*p)] += 1;
        }
        let wanted = (self.pixels.len() as u64 / 10).max(1);
        let (mut had, mut sum) = (0, 0);
        for (value, count) in counts.iter().enumerate().rev() {
            let take = (*count).min(wanted - had);
            had += take;
            sum += take * value as u64;
        }
        sum as f32 / wanted as f32
    }

    /// Sum and count of the light added by the lamp over `area`.
    fn added(lit: &Self, unlit: &Self, area: Area) -> (u64, u64) {
        let (x0, y0, x1, y1) = area;
        let mut sum = 0;
        for y in y0..y1 {
            let row = y * lit.width;
            for x in x0..x1 {
                sum += u64::from(lit.pixels[row + x].saturating_sub(unlit.pixels[row + x]));
            }
        }
        (sum, (x1.saturating_sub(x0) * y1.saturating_sub(y0)) as u64)
    }
}

/// The least width of a face that is judged, in pixels of the camera's picture.
/// SFace compares pictures of 112x112 with the eyes 35 pixels apart. The eyes of
/// a face 72 pixels wide are about 30 apart, so it is enlarged by a fifth at
/// most. On a 640 pixel camera of 75 to 80 degrees that is about 80 cm.
pub const LEAST: f32 = 72.0;
/// Width against the picture from which a face counts as close: what was asked
/// of every face before far ones were judged. A smaller one must pass more.
const CLOSE: f32 = 0.22;
/// The least light the lamp must add on a close face, of 255.
const LAMP: f32 = 30.0;
/// The least it must add on any face. The added light is counted only where it
/// is more than nothing, so noise alone adds some: about 3 for a noise of 5 in a
/// picture, which no number of pixels averages away.
const FAINTEST: f32 = 8.0;
/// No face adds more than this when it is as wide as [`CLOSE`], so a smaller
/// one adds less, by the square of its width. Something that does is nearer
/// than its size says, such as a small print before the camera.
const BRIGHTEST: f32 = 200.0;
/// The face must get this many times the light of what is behind it.
const NEARER: f32 = 1.8;
/// The middle of a face (nose) must get this much more than its edges.
const DEPTH: f32 = 1.12;

/// Whether `face` is smaller in `picture` than a close one.
pub fn small(picture: &Frame, face: &Found) -> bool {
    face.width < picture.width as f32 * CLOSE
}

/// The least and the most light the lamp may add on `face`. Its light falls with
/// the square of the distance, and so with the square of the width of the face.
fn lamp(picture: &Frame, face: &Found) -> (f32, f32) {
    if !small(picture, face) {
        return (LAMP, f32::INFINITY);
    }
    let by = (face.width / (picture.width as f32 * CLOSE)).powi(2);
    ((LAMP * by).max(FAINTEST), BRIGHTEST * by)
}

/// What the lamp's light says about a face.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Light {
    /// Added on the face, of 255, and what it must be at least and at most.
    pub added: f32,
    pub least: f32,
    pub most: f32,
    /// Added on what is well outside the face.
    pub behind: f32,
    /// Added in the middle of the face and near its edge.
    pub middle: f32,
    pub edge: f32,
}

impl Light {
    /// `None` when there is nothing to compare: pictures that do not match, or
    /// a face that is tiny or fills the view.
    pub fn of(lit: &Frame, unlit: &Frame, face: &Found) -> Option<Self> {
        let size = |f: &Frame| (f.width, f.height, f.pixels.len());
        if size(lit) != size(unlit)
            || lit.pixels.len() != lit.width * lit.height
            || face.width < 16.0
            || face.height < 16.0
        {
            return None;
        }
        let mean = |(sum, n): (u64, u64)| (n > 0).then(|| sum as f32 / n as f32);
        let whole = |a| Frame::added(lit, unlit, a);
        let (all, inner) = (whole(lit.scaled(face, 1.0)), whole(lit.scaled(face, 0.4)));
        // The band just inside the box.
        let core = whole(lit.scaled(face, 0.7));
        let edge = (all.0 - core.0, all.1 - core.1);
        // Everything well outside the face.
        let frame = whole((0, 0, lit.width, lit.height));
        let near = whole(lit.scaled(face, 1.6));
        // A face that fills the view leaves nothing to compare with: move back.
        let behind = (frame.0 - near.0, frame.1 - near.1);
        let (least, most) = lamp(lit, face);
        Some(Self {
            added: mean(all)?,
            least,
            most,
            behind: mean(behind)?,
            middle: mean(inner)?,
            edge: mean(edge)?,
        })
    }

    /// Something near and rounded that reflects the lamp.
    pub fn live(&self) -> bool {
        self.added >= self.least
            && self.added <= self.most
            && self.added >= self.behind * NEARER
            && self.middle >= self.edge * DEPTH
    }

    /// The numbers, beside what they must be.
    pub fn numbers(&self) -> String {
        let over = |a: f32, b: f32| if b > 0.0 { format!("{:.2}", a / b) } else { "all".into() };
        let most = if self.most.is_finite() { format!("{:.0}", self.most) } else { "any".into() };
        format!(
            "added {:.1} (least {:.1}, most {most}), near {} (least {NEARER}), depth {} (least {DEPTH})",
            self.added,
            self.least,
            over(self.added, self.behind),
            over(self.middle, self.edge),
        )
    }
}

/// Whether `face` in `lit`, compared with the same scene with the lamp off, is
/// something near and rounded that reflects the lamp: not a screen (which adds
/// nothing), and not paper that is lit like its surroundings or evenly from
/// middle to edge. Not proof against a shaped mask, nor against every print.
/// The numbers are not yet measured on real cameras.
pub fn live(lit: &Frame, unlit: &Frame, face: &Found) -> bool {
    Light::of(lit, unlit, face).is_some_and(|l| l.live())
}

#[cfg(test)]
mod tests {
    use super::*;

    const FACE: Found = Found { x: 40.0, y: 30.0, width: 60.0, height: 60.0, yaw: 0.0 };

    /// A frame from a function of the place: 0 at the middle of the face, 1 at
    /// the edge of its box.
    fn frame(f: impl Fn(f32) -> f32) -> Frame {
        let (width, height) = (160, 120);
        let pixels = (0..width * height)
            .map(|i| {
                let (x, y) = ((i % width) as f32, (i / width) as f32);
                let r = ((x - 70.0) / 30.0).abs().max(((y - 60.0) / 30.0).abs());
                f(r) as u8
            })
            .collect();
        Frame { width, height, pixels }
    }

    fn rounded(r: f32) -> f32 {
        if r < 1.0 { 190.0 - 70.0 * r * r } else { 30.0 }
    }

    #[test]
    fn a_lit_face_in_a_black_room_is_not_dark() {
        let night = frame(|r| if r < 0.9 { 120.0 } else { 2.0 });
        assert!(night.mean() < 25.0 && night.bright() > 60.0, "{} {}", night.mean(), night.bright());
        assert!(frame(|_| 8.0).bright() < 9.0);
        assert_eq!(Frame::default().bright(), 0.0);
    }

    #[test]
    fn only_a_near_rounded_thing_is_live() {
        let dark = frame(|r| if r < 1.0 { 30.0 } else { 20.0 });
        assert!(live(&frame(rounded), &dark, &FACE));
        // A phone screen or no lamp: nothing added.
        assert!(!live(&frame(rounded), &frame(rounded), &FACE));
        // Flat paper filling the view: lit like its surroundings.
        assert!(!live(&frame(|_| 180.0), &frame(|_| 30.0), &FACE));
        // A flat card nearer than the wall: even from middle to edge.
        assert!(!live(&frame(|r| if r < 1.0 { 180.0 } else { 30.0 }), &dark, &FACE));
        // Pictures of different sizes.
        assert!(!live(&frame(rounded), &Frame::default(), &FACE));
    }
}
