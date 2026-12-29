//! Made-up pictures of a lamp-lit head at 30 to 100 cm, 640x360, with noise,
//! through the engine. The lamp's light falls with the square of the distance.
//! They say that the limits hang together, not that a real camera gives these
//! numbers. Where the face is, the test says; no real face and no network.

use nexus_faced::{
    Found, Frame, Model, Stream,
    engine::{self, Limits, Outcome},
    face::Verdict,
    frame,
};
use std::{io, time::Duration};

const WIDTH: usize = 640;
const HEIGHT: usize = 360;
/// Added by the lamp on a face 1 cm away: 107 at 30 cm, 15 at 80 cm.
const LAMP: f32 = 96_000.0;
/// The wall of the room, in cm.
const WALL: f32 = 200.0;

/// The width of a face of 15 cm for a camera of 77.5 degrees, in pixels.
fn wide(cm: f32) -> f32 {
    15.0 / (2.0 * cm * (77.5f32 / 2.0).to_radians().tan()) * WIDTH as f32
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Thing {
    Head,
    /// A flat sheet with a face printed on it, lit evenly.
    Print,
    /// A print whose ink is lighter in the middle, as a head is.
    ShadedPrint,
    /// Shows a face by its own light; the lamp adds nothing.
    Screen,
    /// Nothing but the noise of the camera.
    Nothing,
}

#[derive(Clone, Copy)]
struct Scene {
    thing: Thing,
    cm: f32,
    /// How wide it looks; a print can be any size.
    width: f32,
    /// The light of the room, and the wall behind.
    room: f32,
    wall: f32,
}

fn scene(thing: Thing, cm: f32) -> Scene {
    Scene { thing, cm, width: wide(cm), room: 20.0, wall: WALL }
}

/// The box a detector would give.
fn face(s: &Scene, middle: f32) -> Found {
    let (width, height) = (s.width, s.width * 1.25);
    Found { x: middle - width / 2.0, y: 170.0 - height / 2.0, width, height, yaw: 0.0 }
}

impl Scene {
    fn frame(&self, lit: bool, noise: &mut u32) -> Frame {
        // About normal, with a spread of 4.
        let mut grain = || {
            let mut sum = 0.0;
            for _ in 0..4 {
                *noise ^= *noise << 13;
                *noise ^= *noise >> 17;
                *noise ^= *noise << 5;
                sum += (*noise % 1000) as f32 / 1000.0 - 0.5;
            }
            sum * 4.0 * 3.0f32.sqrt()
        };
        let lamp = |cm: f32| if lit { (LAMP / (cm * cm)).min(235.0) } else { 0.0 };
        let box_ = face(self, 320.0);
        let (rx, ry) = (box_.width / 2.0, box_.height / 2.0);
        let mut pixels = Vec::with_capacity(WIDTH * HEIGHT);
        for y in 0..HEIGHT {
            for x in 0..WIDTH {
                let (dx, dy) = ((x as f32 - 320.0) / rx, (y as f32 - 170.0) / ry);
                let r = dx * dx + dy * dy;
                let sheet = dx.abs() < 1.9 && dy.abs() < 1.5;
                let body = dy > 1.1 && dx.abs() < 2.8;
                let wall = self.room + 0.6 * lamp(self.wall);
                let value = match self.thing {
                    Thing::Nothing => self.room,
                    Thing::Head if r < 1.0 => self.room + lamp(self.cm) * (1.0 - 0.35 * r),
                    Thing::Head if body => self.room + 0.6 * lamp(self.cm),
                    Thing::Print if sheet => self.room + lamp(self.cm),
                    Thing::ShadedPrint if r < 1.0 => self.room + lamp(self.cm) * (1.0 - 0.35 * r),
                    Thing::ShadedPrint if sheet => self.room + lamp(self.cm) * 0.65,
                    Thing::Screen if r < 1.0 => 170.0 - 60.0 * r,
                    _ => wall,
                };
                pixels.push((value + grain()).clamp(0.0, 255.0) as u8);
            }
        }
        Frame { width: WIDTH, height: HEIGHT, pixels }
    }
}

/// The pictures of a scene, lamp on and off in turn.
struct Pictures(Vec<Frame>, usize);

impl Stream for Pictures {
    fn next_frame(&mut self) -> io::Result<Frame> {
        self.1 += 1;
        Ok(self.0[self.1 % self.0.len()].clone())
    }
}

/// Finds what the test says is there, and knows everybody: only the picture's
/// size and light can refuse.
struct Told(Vec<Found>);

impl Model for Told {
    fn id(&self) -> String {
        "told".into()
    }
    fn detect(&self, _: &Frame) -> Vec<Found> {
        self.0.clone()
    }
    fn embed(&self, _: &Frame, _: &Found) -> Option<Vec<f32>> {
        Some(vec![1.0, 0.0])
    }
    fn threshold(&self) -> f32 {
        0.5
    }
}

fn pictures(s: &Scene) -> Pictures {
    let mut noise = 0x2545_f491;
    Pictures((0..6).map(|i| s.frame(i % 2 == 0, &mut noise)).collect(), 0)
}

fn look_at(s: &Scene, faces: Vec<Found>) -> Outcome {
    let limits = Limits { attempt: Duration::from_millis(300), ..Limits::default() };
    let stream: Box<dyn Stream> = Box::new(pictures(s));
    engine::attempt(Ok(stream), &Told(faces), &[vec![1.0, 0.0]], limits, &|| false)
}

fn attempt(s: &Scene) -> Outcome {
    let faces = if s.thing == Thing::Nothing { Vec::new() } else { vec![face(s, 320.0)] };
    look_at(s, faces)
}

const YES: Outcome = Outcome { verdict: Verdict::Yes, judged: true };
const NO: Outcome = Outcome { verdict: Verdict::No, judged: true };

#[test]
fn a_head_is_accepted_up_to_80_cm() {
    for cm in [30.0, 50.0, 80.0] {
        assert_eq!(attempt(&scene(Thing::Head, cm)), YES, "{cm} cm, {} wide", wide(cm));
    }
}

#[test]
fn a_far_face_in_a_dark_room_is_not_called_too_dark() {
    let night = Scene { room: 2.0, ..scene(Thing::Head, 80.0) };
    // The brightest tenth alone would say that it is.
    assert!(pictures(&night).0[0].bright() < 25.0, "{}", pictures(&night).0[0].bright());
    assert_eq!(attempt(&night), YES);
}

#[test]
fn too_far_is_no_yes_and_costs_no_try() {
    let far = attempt(&scene(Thing::Head, 100.0));
    assert_eq!(far, Outcome { verdict: Verdict::Far, judged: false });
    let night = attempt(&Scene { room: 2.0, ..scene(Thing::Head, 100.0) });
    assert!(!night.judged && night.verdict != Verdict::Yes, "{night:?}");
}

#[test]
fn flat_prints_are_refused_at_every_distance() {
    for cm in [30.0, 50.0, 80.0, 100.0] {
        for wall in [WALL, cm + 3.0] {
            let got = attempt(&Scene { wall, ..scene(Thing::Print, cm) });
            assert!(got.verdict != Verdict::Yes, "{cm} cm, wall at {wall}: {got:?}");
        }
    }
}

#[test]
fn a_screen_is_refused_at_every_distance() {
    for cm in [30.0, 50.0, 80.0, 100.0] {
        for room in [2.0, 20.0, 90.0] {
            let got = attempt(&Scene { room, ..scene(Thing::Screen, cm) });
            assert!(got.verdict != Verdict::Yes, "{cm} cm in {room}: {got:?}");
        }
    }
}

#[test]
fn a_small_print_close_to_the_camera_is_refused() {
    // Looks as far as 72 to 120 pixels say, and is lit as from 10 to 20 cm.
    for (cm, width) in [(10.0, 80.0), (14.0, 83.0), (20.0, 75.0), (20.0, 120.0)] {
        for thing in [Thing::Print, Thing::ShadedPrint] {
            let s = Scene { width, ..scene(thing, cm) };
            assert_eq!(attempt(&s), NO, "{thing:?} {cm} cm, {width} wide");
        }
    }
    // Its brightness is what refuses the shaded one.
    let s = Scene { width: 80.0, ..scene(Thing::ShadedPrint, 14.0) };
    let mut p = pictures(&s);
    let (unlit, lit) = (p.next_frame().unwrap(), p.next_frame().unwrap());
    let (lit, unlit) = if lit.mean() > unlit.mean() { (lit, unlit) } else { (unlit, lit) };
    let light = frame::Light::of(&lit, &unlit, &face(&s, 320.0)).unwrap();
    assert!(light.added > light.most && light.middle > light.edge * 1.12, "{light:?}");
}

#[test]
fn two_people_one_at_the_edge_are_refused() {
    for cm in [30.0, 50.0, 80.0] {
        let s = scene(Thing::Head, cm);
        let got = look_at(&s, vec![face(&s, 320.0), face(&s, 600.0)]);
        assert_eq!(got, Outcome { verdict: Verdict::Nobody, judged: false }, "{cm} cm");
    }
}

#[test]
fn noise_is_neither_a_face_nor_a_lamp() {
    let s = scene(Thing::Nothing, 80.0);
    assert!(attempt(&s).verdict != Verdict::Yes);
    // Even where a detector saw a face in it, at any size, in a dark room.
    for room in [2.0, 20.0] {
        for cm in [30.0, 50.0, 80.0] {
            let s = Scene { room, ..scene(Thing::Nothing, cm) };
            let got = look_at(&s, vec![face(&s, 320.0)]);
            assert!(got.verdict != Verdict::Yes, "{cm} cm in {room}: {got:?}");
        }
    }
}

#[test]
fn a_wall_right_behind_a_far_head_refuses_it() {
    // Known and accepted: the wall is then lit nearly as the head is.
    let got = attempt(&Scene { wall: 90.0, ..scene(Thing::Head, 80.0) });
    assert_eq!(got, NO);
}

/// Knows the face in two looks of three, and never three in a row.
struct Wavering(Told, std::sync::atomic::AtomicU32);

impl Model for Wavering {
    fn id(&self) -> String {
        "wavering".into()
    }
    fn detect(&self, picture: &Frame) -> Vec<Found> {
        self.0.detect(picture)
    }
    fn embed(&self, _: &Frame, _: &Found) -> Option<Vec<f32>> {
        let n = self.1.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Some(if n % 3 == 2 { vec![0.0, 1.0] } else { vec![1.0, 0.0] })
    }
    fn threshold(&self) -> f32 {
        0.5
    }
}

#[test]
fn a_far_face_must_be_known_three_times_in_a_row() {
    for (cm, verdict) in [(30.0, Verdict::Yes), (80.0, Verdict::No)] {
        let s = scene(Thing::Head, cm);
        let model = Wavering(Told(vec![face(&s, 320.0)]), Default::default());
        let limits = Limits { attempt: Duration::from_secs(5), ..Limits::default() };
        let stream: Box<dyn Stream> = Box::new(pictures(&s));
        let got = engine::attempt(Ok(stream), &model, &[vec![1.0, 0.0]], limits, &|| false);
        assert_eq!(got.verdict, verdict, "{cm} cm");
    }
}
