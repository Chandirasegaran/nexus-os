//! The status, notice and tile pictures: one 24 by 24 box for all of them,
//! built as SVG in code. `docs/status-icons.md` is the description.

use crate::tokens::{self, size};
use iced::{
    Color,
    widget::{Svg, svg},
};

/// The colours of one icon: the ink, what it sits on, and the state colours
/// that go with that surface.
#[derive(Debug, Clone, Copy)]
pub struct Palette {
    pub ink: Color,
    /// What the icon sits on: the number over the fill and the leaf's vein.
    pub ground: Color,
    pub states: tokens::States,
}

impl Palette {
    /// Light ink means a dark surface.
    pub fn new(ink: Color, ground: Color) -> Self {
        let dark = luminance(ink) > luminance(ground);
        Self {
            ink,
            ground,
            states: if dark { tokens::DARK } else { tokens::LIGHT },
        }
    }
}

/// Relative luminance, as contrast is measured.
pub fn luminance(c: Color) -> f32 {
    let f = |v: f32| {
        if v <= 0.040_45 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * f(c.r) + 0.7152 * f(c.g) + 0.0722 * f(c.b)
}

pub fn contrast(a: Color, b: Color) -> f32 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

fn hex(c: Color) -> String {
    let b = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!("#{:02x}{:02x}{:02x}", b(c.r), b(c.g), b(c.b))
}

/// An SVG with its own colours; `alpha` fades the whole.
pub fn picture<'a>(source: String, width: f32, height: f32, alpha: f32) -> Svg<'a> {
    svg(svg::Handle::from_memory(source.into_bytes()))
        .width(width)
        .height(height)
        .opacity(alpha.clamp(0.0, 1.0))
}

fn document(width: f32, body: &str) -> String {
    format!(
        "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 {width} 24' width='{width}' \
         height='24'>{body}</svg>"
    )
}

fn line(d: &str, colour: &str, width: f32, opacity: f32) -> String {
    if opacity <= 0.01 {
        return String::new();
    }
    format!(
        "<path d='{d}' fill='none' stroke='{colour}' stroke-width='{width}' \
         stroke-linecap='round' stroke-linejoin='round' opacity='{:.2}'/>",
        opacity.min(1.0)
    )
}

fn solid(d: &str, colour: &str, opacity: f32) -> String {
    format!(
        "<path d='{d}' fill='{colour}' stroke='{colour}' stroke-width='1' \
         stroke-linejoin='round' opacity='{:.2}'/>",
        opacity.clamp(0.0, 1.0)
    )
}

fn mask(id: &str, cut: &str) -> String {
    format!(
        "<mask id='{id}' maskUnits='userSpaceOnUse' x='-8' y='-8' width='48' height='40'>\
         <rect x='-8' y='-8' width='48' height='40' fill='#fff'/>{cut}</mask>"
    )
}

/// `body` struck through: the slash draws itself from the top left, with a gap
/// around it.
fn slashed(body: &str, progress: f32, slash: &str) -> String {
    let p = progress.clamp(0.0, 1.0);
    if p <= 0.02 {
        return body.to_owned();
    }
    let end = 4.0 + 16.0 * p;
    let d = format!("M4 4L{end:.2} {end:.2}");
    format!(
        "{}<g mask='url(#s)'>{body}</g>{}",
        mask("s", &line(&d, "#000", 5.5, 1.0)),
        line(&d, slash, 2.0, 1.0)
    )
}

/// One of [`crate::glyph`]'s line symbols in this box.
pub fn glyph_picture(path: &str, ink: Color) -> String {
    document(24.0, &line(path, &hex(ink), size::STROKE, 1.0))
}

// ---- Sound devices ----

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sound {
    Headphones,
    Earbuds,
    Speaker,
}

/// The box is as much higher above the sign as the bar needs below, so that the
/// sign's middle stays the middle.
pub const SOUND_HEIGHT: f32 = 31.0;

/// The sign, and below it the battery as a bar: (percent, charging).
pub fn sound(shape: Sound, level: Option<(u8, bool)>, p: &Palette) -> String {
    let ink = hex(p.ink);
    let sign = match shape {
        Sound::Headphones => {
            line("M4 14v-2a8 8 0 0 1 16 0v2", &ink, 2.0, 1.0)
                + &format!(
                    "<path d='M3 13.500h3.500a1 1 0 0 1 1 1V19a1 1 0 0 1-1 1H5a2 2 0 0 1-2-2z\
                     M21 13.500h-3.500a1 1 0 0 0-1 1V19a1 1 0 0 0 1 1H19a2 2 0 0 0 2-2z' fill='{ink}'/>"
                )
        }
        Sound::Earbuds => solid(
            "M7 4.500a3.500 3.500 0 1 0 0 7h.500V19h2.500V8A3.500 3.500 0 0 0 7 4.500z\
             M17 4.500a3.500 3.500 0 1 1 0 7h-.500V19H14V8a3.500 3.500 0 0 1 3-3.500z",
            &ink,
            1.0,
        ),
        Sound::Speaker => format!(
            "<path fill-rule='evenodd' fill='{ink}' d='M8 3h8a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H8a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2z\
             M12 5.500a1.700 1.700 0 1 0 .01 0zM12 11a3.600 3.600 0 1 0 .01 0z'/>"
        ),
    };
    let bar = level.map_or_else(String::new, |(percent, charging)| {
        let colour = hex(match (charging, percent) {
            (true, _) => p.states.charge,
            (_, 0..=20) => p.states.low,
            _ => p.ink,
        });
        let long = (18.0 * f32::from(percent.min(100)) / 100.0).max(3.0);
        let bolt = if charging {
            let bolt = "M20 12l-4.500 5.500h3L17 22l4.500-5.500h-3z";
            format!(
                "<path d='{bolt}' fill='{0}' stroke='{0}' stroke-width='4' stroke-linejoin='round'/>\
                 <path d='{bolt}' fill='{colour}'/>",
                hex(p.ground)
            )
        } else {
            String::new()
        };
        format!(
            "{bolt}<rect x='3' y='23' width='18' height='3' rx='1.5' fill='{ink}' opacity='.3'/>\
             <rect x='3' y='23' width='{long:.1}' height='3' rx='1.5' fill='{colour}'/>"
        )
    });
    format!(
        "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 -3.5 24 {SOUND_HEIGHT}' width='24' \
         height='{SOUND_HEIGHT}'>{sign}{bar}</svg>"
    )
}

// ---- Battery ----

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Cell {
    #[default]
    Normal,
    Low,
    Charging,
    /// Held at the 80 % limit.
    Limit,
    Saver,
    Performance,
}

impl Cell {
    /// When several apply: charging, limit, low, saver, performance.
    pub fn of(charging: bool, limit: bool, percent: u8, saver: bool, fast: bool) -> Self {
        match () {
            () if charging => Self::Charging,
            () if limit => Self::Limit,
            () if percent <= 20 => Self::Low,
            () if saver => Self::Saver,
            () if fast => Self::Performance,
            () => Self::Normal,
        }
    }

    pub fn fill(self, p: &Palette) -> Color {
        match self {
            Cell::Normal => p.ink,
            Cell::Low => p.states.low,
            Cell::Charging | Cell::Limit => p.states.charge,
            Cell::Saver => p.states.saver,
            Cell::Performance => p.states.performance,
        }
    }

    /// The words for it.
    pub fn name(self) -> &'static str {
        match self {
            Cell::Normal => "",
            Cell::Low => "low",
            Cell::Charging => "charging",
            Cell::Limit => "held at the limit",
            Cell::Saver => "battery saver",
            Cell::Performance => "performance mode",
        }
    }
}

const BOLT: &str = "M2-8.5L-5.5 1.2H-.8L-2 8.5 5.5-1.6H.8z";

/// The symbol about 0,0; `cut` draws its wider shadow for the gap.
fn symbol(cell: Cell, colour: &str, vein: &str, cut: bool) -> String {
    let grow = if cut { 3.6 } else { 0.0 };
    let c = if cut { "#000" } else { colour };
    let filled = |d: &str| {
        format!(
            "<path d='{d}' fill='{c}' stroke='{c}' stroke-width='{}' stroke-linejoin='round'/>",
            1.0 + grow
        )
    };
    match cell {
        Cell::Charging => filled(BOLT),
        Cell::Saver => {
            let mut out = filled("M-6.5 5.5C-8.5-3-2-7.5 7-7.5 8 1.5 3 7.5-4 5.2z")
                + &line("M-7 8L-4.5 5", c, 1.8 + grow, 1.0);
            if !cut {
                out += &line("M-6.8 8L3-3.5", vein, 1.4, 1.0);
            }
            out
        }
        Cell::Limit => {
            line("M-3-7.5v4M3-7.5v4", c, 2.2 + grow, 1.0)
                + &filled("M-5.5-3.5h11V0a5.5 5.5 0 0 1-11 0z")
                + &line("M0 5v3", c, 2.2 + grow, 1.0)
        }
        Cell::Performance => line("M-5.5-.5L0-6 5.5-.5M-5.5 6L0 .5 5.5 6", c, 3.0 + grow, 1.0),
        Cell::Normal | Cell::Low => String::new(),
    }
}

/// Digits as strokes in a box 5 wide and 7 high.
const DIGITS: [&str; 10] = [
    "M2.5 0C.8 0 0 1.2 0 3.5S.8 7 2.5 7 5 5.8 5 3.5 4.2 0 2.5 0z",
    "M.9 1.6L3 0V7",
    "M.2 1.8C.5.6 1.4 0 2.6 0 4 0 4.8.8 4.8 1.9 4.8 3.8 1.5 5 .2 7H5",
    "M.3.8C.9.2 1.7 0 2.5 0 3.9 0 4.7.8 4.7 1.8S3.8 3.4 2.2 3.4C3.9 3.4 5 4.1 5 5.2S4 7 2.5 7C1.6 7 .8 6.7.2 6.1",
    "M3.7 7V0L0 5H5",
    "M4.5 0H.8L.4 3.3C1 2.8 1.7 2.6 2.6 2.6 4 2.6 5 3.5 5 4.8S4 7 2.5 7C1.6 7 .8 6.7.2 6.1",
    "M4.3.4C3.9.1 3.4 0 2.9 0 1.1 0 .1 1.7.1 4.2M.1 4.7a2.45 2.3 0 1 0 4.9 0a2.45 2.3 0 1 0-4.9 0",
    "M0 0H5L1.8 7",
    "M2.5 0a2 1.7 0 1 0 0 3.4a2 1.7 0 1 0 0-3.4M2.5 3.4a2.5 1.8 0 1 0 0 3.6a2.5 1.8 0 1 0 0-3.6",
    "M.7 6.6C1.1 6.9 1.6 7 2.1 7 3.9 7 4.9 5.3 4.9 2.8M4.9 2.3a2.45 2.3 0 1 0-4.9 0a2.45 2.3 0 1 0 4.9 0",
];

/// `value` centred on `x`, its digits 8 high with the top at 8.
fn number(value: u8, x: f32, colour: &str) -> String {
    const WIDE: f32 = 5.0;
    const GAP: f32 = 1.7;
    let text = value.min(100).to_string();
    let n = text.len() as f32;
    let scale = if text.len() > 2 { 0.98 } else { 1.2 };
    let start = -(n * WIDE + (n - 1.0) * GAP) / 2.0;
    let digits: String = text
        .bytes()
        .enumerate()
        .map(|(i, b)| {
            format!(
                "<g transform='translate({:.2} 0)'>{}</g>",
                start + i as f32 * (WIDE + GAP),
                line(DIGITS[usize::from(b - b'0')], colour, 1.7, 1.0)
            )
        })
        .collect();
    format!(
        "<g transform='translate({x} {:.2}) scale({scale})'>{digits}</g>",
        12.0 - 3.5 * scale
    )
}

/// What one battery picture shows.
#[derive(Debug, Clone, Copy)]
pub struct Battery {
    pub percent: u8,
    pub cell: Cell,
    /// The number inside the body, which is then wider.
    pub inside: bool,
    /// Strength of the fill, for the slow breathing while charging.
    pub breath: f32,
}

impl Battery {
    /// The width of its box; the height is 24.
    pub fn width(self) -> f32 {
        if self.inside { 29.0 } else { 24.0 }
    }

    pub fn source(self, p: &Palette) -> String {
        let (w, h) = if self.inside {
            size::BATTERY_INSIDE
        } else {
            size::BATTERY
        };
        let y = 12.0 - h / 2.0;
        let level = (w * f32::from(self.percent.min(100)) / 100.0).max(4.0);
        let ink = hex(p.ink);
        let ground = hex(p.ground);
        let fill = hex(self.cell.fill(p));
        let has = !matches!(self.cell, Cell::Normal | Cell::Low);
        // (x, y, scale) of the symbol.
        let place = match (self.inside, self.cell) {
            (true, _) => (25.0, 12.0, 0.82),
            (false, Cell::Charging) => (10.5, 12.0, 1.0),
            (false, _) => (18.0, 16.5, 0.72),
        };
        let at = |inner: String| {
            format!(
                "<g transform='translate({} {}) scale({})'>{inner}</g>",
                place.0, place.1, place.2
            )
        };
        let middle = !self.inside && self.cell == Cell::Charging;
        let colour = if middle { &ink } else { &fill };
        let body = format!(
            "<rect x='1' y='{y}' width='{w}' height='{h}' rx='{}'",
            size::BATTERY_RADIUS
        );
        let words = |colour: &str| {
            if self.inside {
                number(self.percent, if has { 10.3 } else { 13.0 }, colour)
            } else {
                String::new()
            }
        };
        let cut = if has {
            at(symbol(self.cell, colour, &ground, true))
        } else {
            String::new()
        };
        let end = 1.0 + level;
        let mut out = format!(
            "{}<clipPath id='f'><rect width='{end:.2}' height='24'/></clipPath>\
             <clipPath id='e'><rect x='{end:.2}' width='32' height='24'/></clipPath>\
             <g mask='url(#b)'>{body} fill='{ink}' opacity='{}'/>\
             <path d='M{} 10v4a2 2 0 0 0 0-4z' fill='{ink}' opacity='.55'/>\
             <g clip-path='url(#f)'>{body} fill='{fill}' opacity='{:.2}'/>{}</g>\
             <g clip-path='url(#e)'>{}</g></g>",
            mask("b", &cut),
            p.states.empty,
            w + 2.0,
            self.breath.clamp(0.3, 1.0),
            words(&ground),
            words(&ink),
        );
        if has {
            out += &at(symbol(self.cell, colour, &ground, false));
        }
        document(self.width(), &out)
    }
}

// ---- Wi-Fi and Ethernet ----

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Signal {
    /// Turned off, unplugged or lost: struck through.
    Off,
    /// On, but joined to nothing.
    Idle,
    /// The parts light up in turn.
    Connecting(u8),
    Up,
    NoInternet,
}

fn arc(r: f32) -> String {
    let d = r * std::f32::consts::FRAC_1_SQRT_2;
    format!(
        "M{:.2} {:.2}A{r} {r} 0 0 1 {:.2} {:.2}",
        12.0 - d,
        19.0 - d,
        12.0 + d,
        19.0 - d
    )
}

/// The amber exclamation mark low right, with a gap around it.
fn warning(body: &str, p: &Palette, progress: f32) -> String {
    let amber = hex(p.states.saver);
    let d = "M19.5 13v5M19.5 21.6v.01";
    format!(
        "{}<g mask='url(#w)'>{body}</g>{}",
        mask("w", &line(d, "#000", 5.6, 1.0)),
        line(d, &amber, 2.4, progress)
    )
}

/// `bars` 1 to 3; `t` plays a change from 0 to 1.
pub fn wifi(signal: Signal, bars: u8, p: &Palette, t: f32) -> String {
    let ink = hex(p.ink);
    let lit = match signal {
        Signal::Up | Signal::NoInternet => bars.min(3),
        Signal::Connecting(phase) => phase.min(2) + 1,
        Signal::Off => 3,
        Signal::Idle => 0,
    };
    // Joined to nothing: all of it is equally faint, the dot too.
    let faint = if signal == Signal::Idle { 0.35 } else { 0.28 };
    let dot = if signal == Signal::Idle { faint } else { 1.0 };
    let mut body = format!("<circle cx='12' cy='18.5' r='1.7' fill='{ink}' opacity='{dot}'/>");
    for (i, r) in [5.5, 9.8, 14.0].into_iter().enumerate() {
        let opacity = if (i as u8) < lit { 1.0 } else { faint };
        body += &line(&arc(r), &ink, size::STROKE, opacity);
    }
    document(
        24.0,
        &match signal {
            Signal::Off => slashed(&body, t, &ink),
            Signal::NoInternet => warning(&body, p, t),
            // Faint alone would read as a weak signal, so the cross is bright.
            Signal::Idle => cross(&body, &ink),
            _ => body,
        },
    )
}

/// A small cross low right, with a gap around it: on, but joined to nothing.
fn cross(body: &str, ink: &str) -> String {
    let d = "M15 14l7 7M22 14l-7 7";
    format!(
        "{}<g mask='url(#c)'>{body}</g>{}",
        mask("c", &line(d, "#000", 5.0, 1.0)),
        line(d, ink, size::STROKE, 1.0)
    )
}

pub fn ethernet(signal: Signal, p: &Palette, t: f32) -> String {
    let ink = hex(p.ink);
    let mut body = format!(
        "<rect x='3' y='4' width='18' height='16' rx='{}' fill='none' stroke='{ink}' \
         stroke-width='{}'/>",
        size::SOCKET_RADIUS,
        size::STROKE
    );
    body += &line("M7 16v-5h2.5V8.5h5V11H17v5", &ink, size::STROKE, 1.0);
    for (i, x) in [9.5, 12.0, 14.5].into_iter().enumerate() {
        let opacity = match signal {
            Signal::Connecting(phase) if i as u8 != phase => 0.28,
            Signal::Idle => 0.28,
            _ => 1.0,
        };
        body += &line(&format!("M{x} 16v-2.2"), &ink, size::STROKE, opacity);
    }
    document(
        24.0,
        &match signal {
            Signal::Off => slashed(&body, t, &ink),
            Signal::NoInternet => warning(&body, p, t),
            _ => body,
        },
    )
}

// ---- The notices ----

/// An arc on the right of `x`, growing from nothing.
fn wave(r: f32, grown: f32, ink: &str) -> String {
    let p = grown.clamp(0.0, 1.0);
    if p < 0.03 {
        return String::new();
    }
    let (s, c) = (0.85 * p).sin_cos();
    line(
        &format!(
            "M{:.2} {:.2}A{r} {r} 0 0 1 {:.2} {:.2}",
            9.5 + r * c,
            12.0 - r * s,
            9.5 + r * c,
            12.0 + r * s
        ),
        ink,
        size::STROKE,
        p * 2.0,
    )
}

/// The speaker, its waves as `level` (0 to 1), struck through as `muted`.
pub fn speaker(level: f32, muted: f32, p: &Palette) -> String {
    let ink = hex(p.ink);
    let v = level.clamp(0.0, 1.0) * 3.0;
    let mut body = solid("M3 9.5v5h3.2l4.6 3.8V5.7L6.2 9.5z", &ink, 1.0);
    for (i, r) in [5.0, 8.5, 12.0].into_iter().enumerate() {
        body += &wave(r, v - i as f32, &ink);
    }
    document(24.0, &slashed(&body, muted, &hex(p.states.slash)))
}

/// The sun, its rays growing and turning with `level`.
pub fn sun(level: f32, ink: Color) -> String {
    let ink = hex(ink);
    let v = level.clamp(0.0, 1.0);
    let rays: String = (0..8)
        .map(|i| {
            format!(
                "<g transform='rotate({})'>{}</g>",
                i * 45,
                line(
                    &format!("M0 {:.2}v{:.2}", -(6.0 + 1.4 * v), -(0.3 + 2.6 * v)),
                    &ink,
                    1.8,
                    1.0
                )
            )
        })
        .collect();
    document(
        24.0,
        &format!(
            "<g transform='translate(12 12) rotate({:.1})'><circle r='{:.2}' fill='{ink}'/>{rays}</g>",
            v * 110.0,
            2.8 + 1.7 * v
        ),
    )
}

pub fn microphone(muted: f32, p: &Palette) -> String {
    let ink = hex(p.ink);
    let body = format!("<rect x='9' y='3' width='6' height='11' rx='3' fill='{ink}'/>")
        + &line(
            "M5.5 11.5a6.5 6.5 0 0 0 13 0M12 18v3",
            &ink,
            size::STROKE,
            1.0,
        );
    document(24.0, &slashed(&body, muted, &hex(p.states.slash)))
}

/// An outline that fills from below as `full` goes to 1.
fn filling(d: &str, full: f32, ink: &str) -> String {
    let y = 22.0 - 20.0 * full.clamp(0.0, 1.0);
    format!(
        "{}<clipPath id='k'><rect y='{y:.2}' width='24' height='{:.2}'/></clipPath>\
         <path d='{d}' fill='{ink}' clip-path='url(#k)'/>",
        line(d, ink, 1.8, 1.0),
        24.0 - y
    )
}

/// A key: a rounded square that fills from below, its letter or number turning
/// to the pill's colour once the fill is behind it.
fn key(full: f32, letter: &str, ink: Color, ground: Color) -> String {
    let ink = hex(ink);
    let colour = if full > 0.5 { hex(ground) } else { ink.clone() };
    document(
        24.0,
        &(filling(
            "M5.5 3.5h13a2 2 0 0 1 2 2v13a2 2 0 0 1-2 2h-13a2 2 0 0 1-2-2v-13a2 2 0 0 1 2-2z",
            full,
            &ink,
        ) + &line(letter, &colour, 1.9, 1.0)),
    )
}

pub fn caps_lock(full: f32, ink: Color, ground: Color) -> String {
    key(full, "M8.3 16.7L12 7.3l3.7 9.4M9.6 13.6h4.8", ink, ground)
}

pub fn num_lock(full: f32, ink: Color, ground: Color) -> String {
    key(full, "M10 9l2.5-1.7v9.4M10 16.7h5", ink, ground)
}

/// `x` is -1 left of its place, 0 there, 1 flown out to the right; `radio` is
/// how much of the radio waves has appeared.
pub fn plane(x: f32, radio: f32, ink: Color) -> String {
    let ink = hex(ink);
    let w = radio.clamp(0.0, 1.0);
    let mut out = format!(
        "<g transform='translate({:.2} {:.2}) rotate(90 12 12)' opacity='{:.2}'>\
         <path d='M21 16v-2l-8-5V3.5a1.5 1.5 0 0 0-3 0V9l-8 5v2l8-2.5V19l-2 1.5V22l3.5-1 3.5 1v-1.5L13 19v-5.5z' fill='{ink}'/></g>",
        x * 26.0,
        -x * 5.0,
        (1.3 - x.abs()).clamp(0.0, 1.0),
    );
    if w > 0.02 {
        out += &format!(
            "<circle cx='12' cy='18.5' r='{:.2}' fill='{ink}'/>",
            1.7 * (w * 3.0).min(1.0)
        );
        for (i, r) in [5.5, 9.8, 14.0].into_iter().enumerate() {
            out += &line(&arc(r), &ink, size::STROKE, w * 3.6 - i as f32 - 0.6);
        }
    }
    document(24.0, &out)
}

/// The charger notice: `bolt` drops in from 0 to 1, `level` fills.
pub fn charger(level: f32, bolt: f32, plugged: bool, p: &Palette) -> String {
    let ink = hex(p.ink);
    let fill = if plugged {
        hex(p.states.charge)
    } else {
        ink.clone()
    };
    let y = 12.0 - 26.0 * (1.0 - bolt);
    let width = (size::BATTERY.0 * level.clamp(0.0, 1.0)).max(4.0);
    let body = "<rect x='1' y='6.5' width='19.5' height='11' rx='3.5'";
    document(
        24.0,
        &format!(
            "{}<clipPath id='f'><rect width='{:.2}' height='24'/></clipPath>\
             <g mask='url(#c)'>{body} fill='{ink}' opacity='{}'/>\
             <path d='M21.5 10v4a2 2 0 0 0 0-4z' fill='{ink}' opacity='.55'/>\
             <g clip-path='url(#f)'>{body} fill='{fill}'/></g></g>\
             <g transform='translate(10.5 {y:.2})'>{}</g>",
            mask(
                "c",
                &format!(
                    "<g transform='translate(10.5 {y:.2})'><path d='{BOLT}' fill='#000' \
                     stroke='#000' stroke-width='4.6' stroke-linejoin='round'/></g>"
                )
            ),
            1.0 + width,
            p.states.empty,
            solid(BOLT, &ink, 1.0),
        ),
    )
}

// ---- Quick settings tiles ----

/// A tile's symbol. On and off differ by shape or fill, not only by colour;
/// `t` plays a change once, from 0 to 1. `ground` is what it sits on.
pub fn tile(name: &str, on: bool, t: f32, ink: Color, ground: Color) -> String {
    let i = hex(ink);
    let g = hex(ground);
    let t = t.clamp(0.0, 1.0);
    let stroke = |d: &str| line(d, &i, size::STROKE, 1.0);
    let full = |d: &str| solid(d, &i, 1.0);
    // Struck through while off; the slash draws itself.
    let crossed = |body: String| {
        if on { body } else { slashed(&body, t, &i) }
    };
    // Filled while on.
    let filled = |d: &str| if on { full(d) + &stroke(d) } else { stroke(d) };
    let body = match name {
        "wifi" => crossed(
            format!("<circle cx='12' cy='18.5' r='1.7' fill='{i}'/>")
                + &stroke(&(arc(5.5) + &arc(9.8) + &arc(14.0))),
        ),
        "ethernet" => crossed(
            stroke("M5 4h14a2 2 0 0 1 2 2v12a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V6a2 2 0 0 1 2-2z")
                + &stroke("M7 16v-5h2.5V8.5h5V11H17v5M9.5 16v-2.2M12 16v-2.2M14.5 16v-2.2"),
        ),
        "bluetooth" => crossed(stroke("M7 8l10 8-5 4V4l5 4L7 16")),
        "hotspot" => crossed(stroke(
            "M12 11.5v.01M8.5 15a5 5 0 1 1 7 0M5.5 18a9 9 0 1 1 13 0",
        )),
        // Two ways joining into one.
        "boost" => stroke("M7 20v-3l5-5V4M17 20v-3l-5-5M8.5 7.5 12 4l3.5 3.5"),
        "airplane" => filled(
            "M12 3a1.5 1.5 0 0 1 1.5 1.5V9l8 5v2l-8-2.5V19l2 1.5V22l-3.5-1-3.5 1v-1.5L10.5 19v-5.5l-8 2.5v-2l8-5V4.5A1.5 1.5 0 0 1 12 3z",
        ),
        // The struck bell is the on state, as in the top bar.
        "dnd" => {
            let bell = stroke("M7 16v-5a5 5 0 0 1 10 0v5l2 2H5zM10.5 20.5h3");
            if on { slashed(&bell, t, &i) } else { bell }
        }
        "focus" => {
            let ring = "M12 3.5a8.5 8.5 0 1 0 .01 0z";
            stroke(ring) + &stroke("M12 8a4 4 0 1 0 .01 0z") + &if on {
                full("M12 9.5a2.500 2.500 0 1 0 .01 0z")
            } else {
                String::new()
            }
        }
        "dark" => filled("M19 14.5A8 8 0 1 1 9.5 5a6.5 6.5 0 0 0 9.5 9.5z"),
        "night" => {
            let sun = "M7 16a5 5 0 0 1 10 0z";
            let lines = stroke("M3 16h18M6 20h12M12 5v2.5M5 9l1.8 1.8M19 9l-1.8 1.8");
            filled(sun) + &lines
        }
        "power" => filled("M13 3L5 14h6l-1 7 8-11h-6z"),
        "vpn" => {
            let shield = "M12 3l8 3v6c0 5-4 8-8 9-4-1-8-4-8-9V6z";
            if on {
                full(shield) + &stroke(shield) + &line("M8.5 12l2.5 2.5 4.5-5", &g, 2.0, t)
            } else {
                stroke(shield)
            }
        }
        "screens" => stroke("M3 4h13v10H3zM8 18h5M11 14v4M19 8h2v11h-8v-2"),
        "cast" => {
            stroke("M4 8V5h16v14h-6M4 12a7 7 0 0 1 7 7M4 15.5a3.5 3.5 0 0 1 3.5 3.5M4 19v.01")
        }
        "record" => {
            stroke("M12 3.5a8.5 8.5 0 1 0 .01 0z") + &filled("M12 8.5a3.5 3.5 0 1 0 .01 0z")
        }
        "microphone" => {
            let head = "M9 6a3 3 0 0 1 6 0v5a3 3 0 0 1-6 0z";
            crossed(filled(head) + &stroke("M6 11a6 6 0 0 0 12 0M12 17v4"))
        }
        // The off switches for all programs.
        "camera" => crossed(
            filled("M3 8a2 2 0 0 1 2-2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z")
                + &filled("M16.5 10.5L21 7.5v9l-4.5-3z"),
        ),
        "micaccess" => crossed(
            filled("M10 8a2 2 0 0 1 4 0v3.5a2 2 0 0 1-4 0z")
                + &stroke("M8.5 11.5a3.5 3.5 0 0 0 7 0M12 15v2")
                + &stroke("M12 2.5a9.500 9.500 0 1 0 .01 0z"),
        ),
        "location" => crossed(
            stroke("M12 21s-6.5-6-6.5-11a6.500 6.500 0 0 1 13 0c0 5-6.500 11-6.500 11z")
                + &filled("M12 7.5a2.500 2.500 0 1 0 .01 0z"),
        ),
        "keyboard" => {
            let keys = "M3 10h18v10H3zM6.5 13.5h.01M10 13.5h.01M14 13.5h.01M17.5 13.5h.01M8 17h8";
            let rays = if on {
                line(
                    "M12 3v3M5.5 4.5l1.8 2.3M18.5 4.5l-1.8 2.3",
                    &i,
                    size::STROKE,
                    t,
                )
            } else {
                String::new()
            };
            stroke(keys) + &rays
        }
        "osk" => {
            let keys = "M3 5h18a1.5 1.5 0 0 1 1.5 1.5v10A1.5 1.5 0 0 1 21 18H3a1.5 1.5 0 0 1-1.5-1.5v-10A1.5 1.5 0 0 1 3 5z";
            let dots = "M6 9.5h.01M9.5 9.5h.01M13 9.5h.01M16.5 9.5h.01M8 13.5h8";
            if on {
                full(keys) + &line(dots, &g, size::STROKE, 1.0) + &stroke("M9 20.5l3 2 3-2")
            } else {
                stroke(keys) + &stroke(dots) + &stroke("M9 20.5l3-2 3 2")
            }
        }
        // Filled only as far as the limit while on.
        "limit" => {
            let cell = stroke(
                "M3 7h15a1 1 0 0 1 1 1v8a1 1 0 0 1-1 1H3a1 1 0 0 1-1-1V8a1 1 0 0 1 1-1zM22 10.5v3",
            );
            let level = if on { 1.0 - 0.3 * t } else { 1.0 };
            let mark = if on {
                stroke("M15.5 4v16")
            } else {
                String::new()
            };
            cell + &format!(
                "<rect x='4' y='9.5' width='{:.1}' height='5' rx='1' fill='{i}'/>",
                13.0 * level - if on { 1.0 } else { 0.0 }
            ) + &mark
        }
        "saver" => {
            let leaf = "M5.5 17.5C3.5 9 10 4.5 19 4.5c1 9.500-4 15.500-11 13.200z";
            filled(leaf)
                + &stroke("M5 20l3-3")
                + &line("M8 17.5L15 9", if on { &g } else { &i }, 1.4, 1.0)
        }
        _ => stroke("M12 12m-7 0a7 7 0 1 0 14 0a7 7 0 1 0-14 0"),
    };
    document(24.0, &body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn not_connected_is_not_a_weak_signal() {
        let p = Palette::new(Color::WHITE, Color::BLACK);
        let none = wifi(Signal::Idle, 1, &p, 1.0);
        assert!(none.contains("url(#c)"));
        assert!(!none.contains("fill='#ffffff' opacity='1'"), "the dot is faint too");
        assert!(!wifi(Signal::Up, 1, &p, 1.0).contains("url(#c)"));
        assert_ne!(none, wifi(Signal::Off, 1, &p, 1.0));
    }
    use crate::Ui;
    use nexus_config::Appearance;

    fn mix(a: Color, b: Color, k: f32) -> Color {
        Color {
            r: a.r * k + b.r * (1.0 - k),
            g: a.g * k + b.g * (1.0 - k),
            b: a.b * k + b.b * (1.0 - k),
            a: 1.0,
        }
    }

    #[test]
    fn battery_numbers_and_colours_can_be_read() {
        for dark in [false, true] {
            let ui = Ui::new(&Appearance {
                dark,
                ..Appearance::default()
            });
            // The top bar, and the panel.
            for (ink, ground) in [(ui.rail_ink(), ui.rail()), (ui.ink(), ui.surface())] {
                let p = Palette::new(ink, ground);
                for cell in [
                    Cell::Normal,
                    Cell::Low,
                    Cell::Charging,
                    Cell::Limit,
                    Cell::Saver,
                    Cell::Performance,
                ] {
                    let fill = cell.fill(&p);
                    let over = contrast(ground, fill);
                    assert!(over >= 4.5, "{cell:?} dark={dark} on fill: {over}");
                }
                let empty = contrast(ink, mix(ink, ground, p.states.empty));
                assert!(empty >= 4.5, "dark={dark} beside the fill: {empty}");
            }
        }
    }

    #[test]
    fn the_first_that_applies_wins() {
        assert_eq!(Cell::of(true, true, 5, true, true), Cell::Charging);
        assert_eq!(Cell::of(false, true, 5, true, true), Cell::Limit);
        assert_eq!(Cell::of(false, false, 20, true, true), Cell::Low);
        assert_eq!(Cell::of(false, false, 21, true, true), Cell::Saver);
        assert_eq!(Cell::of(false, false, 21, false, true), Cell::Performance);
        assert_eq!(Cell::of(false, false, 21, false, false), Cell::Normal);
    }
}
