//! Our own icons, drawn from parts (path, colour, motion) as in the approved
//! prototype. They move once, 0.2 to 0.6 s, when the app says so, and stand
//! still otherwise.
//!
//! ```no_run
//! # use nexus_ui::anim_icon::{self, Icon, Motion};
//! # use std::time::Instant;
//! # #[derive(Clone)] enum Message {}
//! # let ui = nexus_ui::Ui::new(&Default::default());
//! let mut motion = Motion::new(false);
//! motion.play(Instant::now()); // when shown, or when the value changes
//! let icon: iced::Element<'_, Message> =
//!     anim_icon::view(Icon::Network, 36.0, &ui, &motion).into();
//! // While `motion.moving()`, subscribe to `iced::window::frames()` and call
//! // `motion.tick(now)`; afterwards ask for nothing.
//! ```

use crate::Ui;
use iced::widget::{Svg, svg};
use nexus_motion::{EASE, Policy};
use std::{fmt::Write, time::Instant};

/// Longest motion with its delay; after this every icon is at rest.
pub const LONGEST: f32 = 0.6;

/// When the icons that share it last started moving.
#[derive(Debug, Clone, Copy, Default)]
pub struct Motion {
    from: Option<Instant>,
    now: Option<Instant>,
    reduce: bool,
}

impl Motion {
    /// `reduce` is the user's "reduce motion"; with it nothing ever moves.
    pub fn new(reduce: bool) -> Self {
        Self {
            reduce: !matches!(crate::motion::policy(reduce), Policy::Full),
            ..Self::default()
        }
    }

    pub fn play(&mut self, now: Instant) {
        if !self.reduce {
            self.from = Some(now);
            self.now = Some(now);
        }
    }

    /// Moves the clock on; true while something still moves.
    pub fn tick(&mut self, now: Instant) -> bool {
        self.now = Some(now);
        if self.from.is_some_and(|f| seconds(f, now) >= LONGEST) {
            self.from = None;
        }
        self.moving()
    }

    pub fn moving(&self) -> bool {
        self.from.is_some()
    }

    /// Seconds since the start, `None` at rest.
    fn at(&self) -> Option<f32> {
        Some(seconds(self.from?, self.now?))
    }
}

fn seconds(from: Instant, to: Instant) -> f32 {
    to.saturating_duration_since(from).as_secs_f32()
}

/// How one part moves. The points are the centres the motion turns around.
#[derive(Debug, Clone, Copy)]
enum Move {
    Still,
    /// Comes up from a little below, fading in.
    Rise,
    /// Grows with a small overshoot.
    Pop(f32, f32),
    /// Swings like a bell hung at the point.
    Swing(f32, f32),
    /// One turn around the point.
    Turn(f32, f32),
    /// Fills from the left edge at this x.
    Fill(f32),
    /// Slides in from the left.
    Slide,
    /// A line of about this length draws itself.
    Draw(f32),
    /// Pressed down and released.
    Press,
}

#[derive(Debug, Clone, Copy)]
enum Ink {
    Fill(&'static str),
    Line(&'static str, f32),
}

#[derive(Debug, Clone, Copy)]
struct Part {
    d: &'static str,
    ink: Ink,
    motion: Move,
    delay: f32,
}

impl Part {
    const fn on(mut self, motion: Move) -> Self {
        self.motion = motion;
        self
    }
    const fn late(mut self, delay: f32) -> Self {
        self.delay = delay;
        self
    }
}

const fn f(d: &'static str, colour: &'static str) -> Part {
    Part {
        d,
        ink: Ink::Fill(colour),
        motion: Move::Still,
        delay: 0.0,
    }
}

const fn ln(d: &'static str, colour: &'static str, width: f32) -> Part {
    Part {
        d,
        ink: Ink::Line(colour, width),
        motion: Move::Still,
        delay: 0.0,
    }
}

const G: &str = "#6fb398";
const B: &str = "#7fafc4";
const Y: &str = "#edbb2a";
const R: &str = "#de6f52";
/// Pale shapes: darker on light ground. Replaced while drawing.
const W: &str = "W";
/// Signs inside coloured shapes stay white.
const WHITE: &str = "#f3f7f4";
const D: &str = "#24574a";
const PC: &str = "#1d63c4";
const PALE_DARK: &str = "#dce9e2";
const PALE_LIGHT: &str = "#8fa79b";

macro_rules! icons {
    ($($name:ident: $parts:expr,)*) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum Icon { $($name,)* }

        impl Icon {
            pub const ALL: &[Icon] = &[$(Icon::$name,)*];

            fn parts(self) -> &'static [Part] {
                match self { $(Icon::$name => const { &$parts },)* }
            }
        }
    };
}

use Move::{Draw, Fill, Pop, Press, Rise, Slide, Swing, Turn};

icons! {
    Home: [f("M8 18h24v18H8z", G), f("M20 3l18 17H2z", R).on(Rise), f("M16 25h8v11h-8z", D)],
    System: [
        f("M3 6h34v23H3z", B), f("M7 10h26v15H7z", D), f("M7 20h18v5H7z", Y).on(Fill(7.0)),
        f("M12 32h16v4H12z", W),
    ],
    Devices: [
        f("M20 3c9 0 13 7 13 17s-4 17-13 17S7 30 7 20 11 3 20 3z", B),
        ln("M14 14l12 12-6 5V9l6 5-12 12", WHITE, 2.6).on(Draw(74.0)),
    ],
    Mouse: [
        f("M20 3c8 0 12 5 12 12v10c0 7-4 12-12 12S8 32 8 25V15C8 8 12 3 20 3z", W),
        f("M18.500 9h3v8h-3z", R).on(Press), f("M8 20h24v2H8z", D),
    ],
    Buds: [
        f("M12 5a8 8 0 1 0 .01 0z", W), f("M10 18h6v16h-6z", W).on(Rise),
        f("M28 5a8 8 0 1 0 .01 0z", G), f("M24 18h6v16h-6z", G).on(Rise).late(0.09),
    ],
    Network: [
        ln("M4 15a23 23 0 0 1 32 0", B, 4.0).on(Rise).late(0.18),
        ln("M10 22a14.500 14.500 0 0 1 20 0", G, 4.0).on(Rise).late(0.09),
        f("M20 26a4.500 4.500 0 1 0 .01 0z", Y).on(Rise),
    ],
    Look: [
        f("M5 5h14v14H5z", G).on(Pop(12.0, 12.0)),
        f("M21 5h14v14H21z", Y).on(Pop(28.0, 12.0)).late(0.05),
        f("M5 21h14v14H5z", B).on(Pop(12.0, 28.0)).late(0.1),
        f("M28 21a7 7 0 1 0 .01 0z", R).on(Pop(28.0, 28.0)).late(0.15),
    ],
    Backup: [
        f("M5 9h30v22H5z", B), f("M5 27h30v9H5z", D), f("M27 30h4v3h-4z", Y).on(Pop(29.0, 31.5)),
        ln("M20 23V13M15 18l5-5 5 5", WHITE, 3.2).on(Rise),
    ],
    Apps: [
        f("M4 12h32v24H4z", Y), f("M4 12h32v6H4z", R), f("M14 4h12v4h-8v4h-4zM26 4h-4v8h4z", R),
        f("M14 24h12v4H14z", D).on(Fill(14.0)),
    ],
    Accounts: [f("M20 4a8 8 0 1 0 .01 0z", Y).on(Rise), f("M5 36a15 14 0 0 1 30 0z", G)],
    Time: [
        f("M20 3a17 17 0 1 0 .01 0z", W), ln("M20 20V9", D, 3.0), ln("M20 20h8", R, 3.0),
        ln("M20 20V9", D, 3.0).on(Turn(20.0, 20.0)),
    ],
    Access: [
        f("M20 3a17 17 0 1 0 .01 0z", B), f("M20 8a3.200 3.200 0 1 0 .01 0z", WHITE).on(Rise),
        ln("M11 17l9 2 9-2M20 19v6l-4 7M20 25l4 7", WHITE, 3.0).on(Draw(42.0)),
    ],
    Privacy: [
        f("M20 3l15 5v11c0 9-6 15-15 18C11 34 5 28 5 19V8z", G),
        ln("M13 20l5 5 9-10", WHITE, 4.0).on(Draw(22.0)),
    ],
    Update: [
        ln("M33 20a13 13 0 0 1-23 8", G, 4.0).on(Turn(20.0, 20.0)),
        ln("M7 20a13 13 0 0 1 23-8", Y, 4.0).on(Turn(20.0, 20.0)),
        f("M32 4v10H22z", Y).on(Turn(20.0, 20.0)),
        f("M8 36V26h10z", G).on(Turn(20.0, 20.0)),
    ],
    Display: [
        f("M3 7h34v22H3z", W), f("M6 10h28v16H6z", D),
        f("M20 12a6 6 0 1 0 .01 0z", Y).on(Pop(20.0, 18.0)), f("M13 32h14v4H13z", W),
    ],
    Sound: [
        f("M4 14h7l10-9v30l-10-9H4z", B), ln("M26 14a9 9 0 0 1 0 12", Y, 3.5).on(Rise),
        ln("M31 9a16 16 0 0 1 0 22", G, 3.5).on(Rise).late(0.09),
    ],
    Bell: [
        f("M20 4c8 0 11 6 11 13v8l4 5H5l4-5v-8C9 10 12 4 20 4z", Y).on(Swing(20.0, 4.0)),
        f("M15 32h10a5 5 0 0 1-10 0z", R).on(Swing(20.0, 4.0)),
    ],
    Power: [
        f("M3 11h31v18H3z", W), f("M35 16h3v8h-3z", W), f("M6 14h25v12H6z", D),
        f("M6 14h18v12H6z", G).on(Fill(6.0)),
    ],
    Windows: [
        f("M3 6h16v28H3z", B).on(Slide),
        f("M21 6h16v13H21z", Y).on(Pop(29.0, 12.5)).late(0.05),
        f("M21 21h16v13H21z", G).on(Pop(29.0, 27.5)).late(0.1),
    ],
    Keys: [
        f("M2 10h36v21H2z", W), f("M6 14h5v5H6zM13 14h5v5h-5zM27 14h7v5h-7z", D),
        f("M20 14h5v5h-5z", R).on(Press), f("M10 23h20v4H10z", D),
    ],
    About: [
        f("M9 9h22v22H9z", G), f("M15 15h10v10H15z", Y).on(Pop(20.0, 20.0)),
        ln("M14 9V4M20 9V4M26 9V4M14 31v5M20 31v5M26 31v5M9 14H4M9 20H4M9 26H4M31 14h5M31 20h5M31 26h5", B, 2.5),
    ],
    Boot: [
        f("M3 5h34v30H3z", B), f("M7 9h26v22H7z", D),
        f("M10 12h13v3H10z", WHITE), f("M10 25h16v3H10z", WHITE),
        f("M7 17h26v6H7z", Y).on(Fill(7.0)), f("M27 18l4 2-4 2z", D).on(Slide),
    ],
    Moon: [
        f("M27 27A15 15 0 0 1 13 6a15 15 0 1 0 20 20 15 15 0 0 1-6 1z", Y).on(Turn(19.0, 21.0)),
        f("M29 6l1.500 4 4 1.500-4 1.500L29 17l-1.500-4-4-1.500 4-1.500z", W)
            .on(Pop(29.0, 11.5)).late(0.05),
    ],
    Cable: [
        f("M12 4h16v14H12z", W), f("M15 8h2v6h-2zM19 8h2v6h-2zM23 8h2v6h-2z", D),
        ln("M20 18v9a6 6 0 0 1-12 0", G, 4.0).on(Draw(28.0)),
    ],
    Hotspot: [
        f("M20 16a4 4 0 1 0 .01 0z", Y),
        ln("M12 27a10 10 0 1 1 16 0", G, 3.5).on(Rise).late(0.09),
        ln("M7 33a17 17 0 1 1 26 0", B, 3.5).on(Rise).late(0.18),
    ],
    Finger: [
        ln("M9 24v-5a11 11 0 0 1 22 0v8", G, 3.0).on(Draw(48.0)),
        ln("M15 31V20a5 5 0 0 1 10 0v13", Y, 3.0).on(Draw(40.0)),
        ln("M20 20v15", R, 3.0).on(Draw(15.0)),
    ],
    Camera: [
        f("M4 11h22v18H4z", B), f("M28 17l9-5v16l-9-5z", G).on(Slide),
        f("M9 16h5v5H9z", R).on(Pop(11.5, 18.5)),
    ],
    Beside: [f("M3 12h20v18H3z", PC), f("M25 12h12v18H25z", Y).on(Slide)],
    Free: [ln("M4 13h32v16H4z", W, 2.5), f("M22 11h16v20H22z", Y).on(Pop(30.0, 21.0))],
    Erase: [f("M3 11h34v20H3z", Y).on(Fill(3.0)), f("M28 25a4 4 0 1 0 .01 0z", R)],
    Hand: [
        f("M3 12h9v18H3z", PC), f("M14 12h7v18h-7z", G), f("M23 12h14v18H23z", Y),
        f("M17 4h3v32h-3z", W).on(Slide),
    ],
}

fn ease(p: f32) -> f32 {
    EASE.solve(f64::from(p.clamp(0.0, 1.0))) as f32
}

/// Keyframes of (where in the motion, value), eased between each pair.
fn keys(p: f32, k: &[(f32, f32)]) -> f32 {
    for w in k.windows(2) {
        if p <= w[1].0 {
            return w[0].1 + (w[1].1 - w[0].1) * ease((p - w[0].0) / (w[1].0 - w[0].0));
        }
    }
    k[k.len() - 1].1
}

/// The attributes a part has `t` seconds after the start.
fn moved(motion: Move, t: f32, out: &mut String) {
    let lasts = match motion {
        Move::Still => return,
        Pop(..) => 0.34,
        Rise | Slide | Press => 0.4,
        Fill(_) | Draw(_) => 0.5,
        Swing(..) | Turn(..) => 0.6,
    };
    if t >= lasts {
        return;
    }
    let p = (t / lasts).max(0.0);
    let _ = match motion {
        Move::Still => Ok(()),
        Rise => write!(
            out,
            " opacity='{:.3}' transform='translate(0 {:.3})'",
            0.15 + 0.85 * ease(p),
            5.0 * (1.0 - ease(p))
        ),
        Pop(x, y) => {
            let s = keys(p, &[(0.0, 0.2), (0.6, 1.14), (1.0, 1.0)]);
            write!(
                out,
                " transform='translate({x} {y}) scale({s:.3}) translate(-{x} -{y})'"
            )
        }
        Swing(x, y) => {
            let a = keys(
                p,
                &[(0.0, 0.0), (0.2, 18.0), (0.45, -14.0), (0.7, 8.0), (1.0, 0.0)],
            );
            write!(out, " transform='rotate({a:.2} {x} {y})'")
        }
        Turn(x, y) => write!(
            out,
            " transform='rotate({:.2} {x} {y})'",
            -360.0 * (1.0 - ease(p))
        ),
        Fill(x) => write!(
            out,
            " transform='translate({x} 0) scale({:.3} 1) translate(-{x} 0)'",
            ease(p).max(0.001)
        ),
        Slide => write!(out, " transform='translate({:.3} 0)'", -10.0 * (1.0 - ease(p))),
        // Nothing of the line at first, not even its round end.
        Draw(_) if p == 0.0 => write!(out, " opacity='0'"),
        Draw(len) => write!(
            out,
            " stroke-dasharray='{len} {len}' stroke-dashoffset='{:.2}'",
            len * (1.0 - ease(p))
        ),
        Press => write!(
            out,
            " transform='translate(0 {:.3})'",
            keys(p, &[(0.0, 0.0), (0.4, 2.5), (1.0, 0.0)])
        ),
    };
}

/// The drawing as SVG, `t` seconds after the start or at rest. The box has a
/// small margin for the parts that move in from outside.
fn source(icon: Icon, dark: bool, t: Option<f32>) -> String {
    let mut s = String::from("<svg xmlns='http://www.w3.org/2000/svg' viewBox='-3 -3 46 46'>");
    let pale = if dark { PALE_DARK } else { PALE_LIGHT };
    for part in icon.parts() {
        let colour = |c: &'static str| if c == W { pale } else { c };
        let _ = match part.ink {
            Ink::Fill(c) => write!(s, "<path d='{}' fill='{}'", part.d, colour(c)),
            Ink::Line(c, width) => write!(
                s,
                "<path d='{}' fill='none' stroke='{}' stroke-width='{width}' \
                 stroke-linecap='round' stroke-linejoin='round'",
                part.d,
                colour(c)
            ),
        };
        if let Some(t) = t {
            moved(part.motion, t - part.delay, &mut s);
        }
        s.push_str("/>");
    }
    s.push_str("</svg>");
    s
}

/// The icon as it is now, `size` logical pixels square. Drawn as a vector, so
/// it is sharp at every scale.
pub fn view<'a>(icon: Icon, size: f32, ui: &Ui, motion: &Motion) -> Svg<'a> {
    let drawing = source(icon, ui.dark, motion.at());
    svg(svg::Handle::from_memory(drawing.into_bytes()))
        .width(size)
        .height(size)
        .opacity(ui.alpha)
}

#[cfg(test)]
mod tests {
    use super::*;
    use resvg::{tiny_skia, usvg};
    use std::time::Duration;

    fn pixels(drawing: &str) -> Vec<u8> {
        let tree = usvg::Tree::from_str(drawing, &usvg::Options::default()).expect("valid SVG");
        let mut map = tiny_skia::Pixmap::new(46, 46).expect("a picture");
        resvg::render(&tree, tiny_skia::Transform::identity(), &mut map.as_mut());
        map.data().to_vec()
    }

    #[test]
    fn every_icon_draws_and_ends_at_rest() {
        for &icon in Icon::ALL {
            for dark in [true, false] {
                let rest = source(icon, dark, None);
                assert!(pixels(&rest).iter().any(|&b| b != 0), "{icon:?}");
                assert!(!rest.contains("transform") && !rest.contains("dash"));
                assert_eq!(rest, source(icon, dark, Some(LONGEST)), "{icon:?}");
                for t in [0.0, 0.1, 0.3] {
                    pixels(&source(icon, dark, Some(t)));
                }
                assert_ne!(rest, source(icon, dark, Some(0.01)), "{icon:?} never moves");
            }
        }
    }

    #[test]
    fn colours_follow_the_theme_and_white_signs_stay() {
        assert!(source(Icon::Keys, true, None).contains(PALE_DARK));
        assert!(source(Icon::Keys, false, None).contains(PALE_LIGHT));
        assert!(source(Icon::Privacy, false, None).contains(WHITE));
    }

    #[test]
    fn plays_once_and_not_with_reduce_motion() {
        let now = Instant::now();
        let mut m = Motion::default();
        assert!(!m.moving());
        m.play(now);
        assert!(m.tick(now + Duration::from_millis(300)));
        assert!(!m.tick(now + Duration::from_millis(700)));
        assert_eq!(m.at(), None);
        let mut still = Motion {
            reduce: true,
            ..Motion::default()
        };
        still.play(now);
        assert!(!still.moving());
    }
}
