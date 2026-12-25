//! The on-screen notices: one pill, at the bottom for keys and switches, at
//! the top for the charger. A new one changes the one that is showing. It moves
//! with the springs of `prototypes/status/osd.html` and then draws nothing.

use crate::{app::Data, app::Message, flyouts::quick};
use iced::{
    Alignment, Color, Element, Length, Point, Shadow, Vector,
    widget::{Space, column, container, pin, row, stack, text},
};
use nexus_motion::Spring;
use nexus_ui::{
    glyph,
    status::{self as art, Palette},
    tokens::size,
};
use std::time::{Duration, Instant};

/// The surface's size; wider than any pill, with room for the shadow.
pub const WIDTH: u32 = 460;
pub const HEIGHT: u32 = 96;
/// The pill's distance from the surface's edge away from the screen's edge.
const MARGIN: f32 = 14.0;
/// A bar notice's width, and the widest a text one grows.
const BAR_WIDTH: f32 = 300.0;
const WIDEST: f32 = 420.0;
/// Room beside the words: the same as it looks, left and right.
const LEFT: f32 = 18.0;
const GAP: f32 = 14.0;
const RIGHT: f32 = 22.0;
/// The heading's and the second line's text sizes.
const HEADING: f32 = 15.0;
const UNDER: f32 = 12.5;
/// How long leaving takes, at most.
pub const LEAVING: u64 = 450;

#[derive(Debug, Clone, PartialEq)]
pub enum Notice {
    Volume,
    /// The screen, by ddcutil's number; `None` is the built-in one.
    Brightness(Option<u32>),
    Microphone(bool),
    Caps(bool),
    Num(bool),
    Airplane(bool),
    /// Plugged in or not.
    Charger(bool),
    Media,
    Layout(String),
    /// Something the window manager says, such as where a gap went.
    Said(String),
    /// Off, Low, High or Auto.
    KeyboardLight(String),
}

impl Notice {
    pub fn top(&self) -> bool {
        matches!(self, Notice::Charger(_))
    }

    /// How long it stays after the last change.
    pub fn stays(&self) -> u64 {
        if self.top() { 2500 } else { 1500 }
    }

    fn has_bar(&self) -> bool {
        matches!(self, Notice::Volume | Notice::Brightness(_))
    }

    fn kind(&self) -> std::mem::Discriminant<Notice> {
        std::mem::discriminant(self)
    }
}

/// How wide `words` are on one line, in the font they are drawn in.
fn measure(words: &str, size: f32, font: iced::Font) -> f32 {
    laid_out(words, size, font, iced::Size::INFINITE).width
}

/// How tall `words` are in the panels' usual size when they may be `room` wide.
pub fn height(words: &str, font: iced::Font, room: f32) -> f32 {
    let bounds = iced::Size::new(room, f32::INFINITY);
    laid_out(words, crate::app::TEXT, font, bounds).height
}

fn laid_out(words: &str, size: f32, font: iced::Font, bounds: iced::Size) -> iced::Size {
    use iced::advanced::text::{self, Paragraph};
    type Shaped = <iced::Renderer as text::Renderer>::Paragraph;
    Shaped::with_text(text::Text {
        content: words,
        bounds,
        size: size.into(),
        line_height: text::LineHeight::default(),
        font,
        align_x: text::Alignment::Default,
        align_y: iced::alignment::Vertical::Top,
        shaping: text::Shaping::Advanced,
        wrapping: if bounds.width.is_finite() {
            text::Wrapping::default()
        } else {
            text::Wrapping::None
        },
    })
    .min_bounds()
}

/// A line as it fits `room`: cut off with an ellipsis if it must be.
pub(crate) fn fitted(words: String, size: f32, font: iced::Font, room: f32) -> String {
    if measure(&words, size, font) <= room {
        return words;
    }
    let mut cut = words;
    while cut.pop().is_some() {
        let short = format!("{}…", cut.trim_end());
        if measure(&short, size, font) <= room {
            return short;
        }
    }
    cut
}

/// The most room the words of a text notice get.
const WORDS: f32 = WIDEST - LEFT - size::PILL_ICON - GAP - RIGHT;

/// The two lines as drawn.
fn lines(notice: &Notice, data: &Data) -> (String, String) {
    let (heading, under) = words(notice, data);
    (
        fitted(heading, HEADING, nexus_ui::bold(), WORDS),
        fitted(under, UNDER, nexus_ui::ui_font(), WORDS),
    )
}

/// How wide the pill is: a bar one is fixed, a text one is as wide as its
/// longest line needs.
fn width(notice: &Notice, data: &Data) -> f64 {
    if notice.has_bar() {
        return f64::from(BAR_WIDTH);
    }
    let (heading, under) = lines(notice, data);
    let longest = measure(&heading, HEADING, nexus_ui::bold()).max(measure(
        &under,
        UNDER,
        nexus_ui::ui_font(),
    ));
    f64::from((LEFT + size::PILL_ICON + GAP + longest + RIGHT).ceil())
}

/// What a bar notice shows: the level 0 to 1, and whether it is muted.
pub fn level(notice: &Notice, data: &Data) -> (f64, bool) {
    let sys = &data.sys;
    match notice {
        Notice::Volume => sys.speaker().map_or((0.0, false), |d| {
            (f64::from(d.volume.min(100)) / 100.0, d.muted)
        }),
        Notice::Brightness(display) => {
            let percent = sys
                .screens()
                .iter()
                .find(|s| s.display == *display)
                .map_or(0, |s| s.percent);
            (f64::from(percent) / 100.0, false)
        }
        Notice::Charger(_) => (
            sys.power
                .battery
                .as_ref()
                .map_or(0.0, |b| f64::from(b.percent) / 100.0),
            false,
        ),
        _ => (0.0, false),
    }
}

/// The heading and the line under it.
pub fn words(notice: &Notice, data: &Data) -> (String, String) {
    let sys = &data.sys;
    let on = |b: bool| if b { "on" } else { "off" };
    let one = |s: String| (s, String::new());
    match notice {
        Notice::Volume => match sys.speaker() {
            None => one("No sound device".into()),
            Some(d) if d.muted => one("Volume muted".into()),
            Some(d) => one(format!("Volume {}%", d.volume)),
        },
        Notice::Brightness(_) => one(format!(
            "Brightness {}%",
            (level(notice, data).0 * 100.0).round()
        )),
        Notice::Microphone(muted) => one(format!("Microphone {}", on(!muted))),
        Notice::Caps(b) => one(format!("Caps Lock {}", on(*b))),
        Notice::Num(b) => one(format!("Num Lock {}", on(*b))),
        Notice::Airplane(b) => one(format!("Aeroplane mode {}", on(*b))),
        Notice::Charger(plugged) => {
            let Some(b) = &sys.power.battery else {
                return one(if *plugged {
                    "Charger connected".into()
                } else {
                    "On battery".into()
                });
            };
            let p = b.percent;
            if !plugged {
                let left = b
                    .seconds_to_empty
                    .map_or_else(String::new, |s| format!("{} left", quick::duration(s)));
                (format!("On battery, {p}%"), left)
            } else if let Some(limit) = sys.held(b) {
                (format!("Held at {limit}%"), "Battery limit is on".into())
            } else {
                let full = b
                    .seconds_to_full
                    .map_or_else(String::new, |s| format!("{} to full", quick::duration(s)));
                (format!("Charging, {p}%"), full)
            }
        }
        Notice::Media => one(sys.media.active_player().map_or_else(
            || "Nothing playing".into(),
            |p| {
                if p.title.is_empty() {
                    p.identity.clone()
                } else {
                    p.title.clone()
                }
            },
        )),
        Notice::Layout(name) => one(name.clone()),
        Notice::Said(text) => one(text.clone()),
        Notice::KeyboardLight(level) => one(format!("Keyboard light: {level}")),
    }
}

/// The springs, with the prototype's frequency and damping.
#[derive(Debug, Clone, Copy)]
struct Springs {
    show: Spring,
    width: Spring,
    words: Spring,
    level: Spring,
    /// The slash, or the key's fill.
    mark: Spring,
    plane: Spring,
    radio: Spring,
    bolt: Spring,
    kick: Spring,
}

pub struct Pill {
    pub id: iced::window::Id,
    pub serial: u64,
    pub notice: Notice,
    pub leaving: bool,
    born: Instant,
    s: Springs,
    /// Reduced motion: only fade.
    still: bool,
    /// The words last told.
    said: String,
}

impl Pill {
    pub fn new(id: iced::window::Id, notice: Notice, still: bool, data: &Data) -> Self {
        let born = Instant::now();
        let rest = |v: f64, omega: f64, zeta: f64| Spring::tuned(v, v, Duration::ZERO, omega, zeta);
        let s = Springs {
            show: rest(0.0, 15.0, 0.86),
            width: rest(width(&notice, data), 17.0, 0.85),
            words: rest(0.0, 14.0, 1.0),
            level: rest(0.0, 20.0, 0.9),
            mark: rest(0.0, 16.0, 0.95),
            plane: rest(-1.0, 8.0, 0.9),
            radio: rest(0.0, 8.0, 1.0),
            bolt: rest(0.0, 13.0, 0.55),
            kick: rest(0.0, 24.0, 0.35),
        };
        let mut pill = Self {
            id,
            serial: 0,
            notice: notice.clone(),
            leaving: false,
            born,
            s,
            still,
            said: String::new(),
        };
        // The bar starts where the value was before the change.
        let (value, _) = level(&notice, data);
        pill.s.level = Spring::tuned(value, value, Duration::ZERO, 20.0, 0.9);
        if matches!(notice, Notice::Charger(_)) {
            pill.s.level = Spring::tuned(0.0, 0.0, Duration::ZERO, 5.5, 1.0);
        }
        pill.show(notice, true, data);
        pill
    }

    fn now(&self) -> Duration {
        self.born.elapsed()
    }

    /// Change what is shown, or show it again.
    pub fn show(&mut self, notice: Notice, fresh: bool, data: &Data) {
        let now = self.now();
        let other = fresh || self.notice.kind() != notice.kind();
        self.leaving = false;
        self.s.show.retarget(1.0, now);
        self.s.width.retarget(width(&notice, data), now);
        if other || self.notice != notice {
            let start = |from: f64, to: f64, omega: f64, zeta: f64| {
                Spring::tuned(from, to, now, omega, zeta)
            };
            self.s.words = start(0.0, 1.0, 14.0, 1.0);
            match &notice {
                Notice::Caps(on) | Notice::Num(on) => {
                    let was = if *on { 0.0 } else { 1.0 };
                    self.s.mark = start(was, 1.0 - was, 16.0, 0.9);
                }
                Notice::Microphone(muted) => {
                    let was = if *muted { 0.0 } else { 1.0 };
                    self.s.mark = start(was, 1.0 - was, 16.0, 1.0);
                }
                Notice::Airplane(on) => {
                    // In from the left, or out to the right.
                    self.s.plane = if *on {
                        start(-1.0, 0.0, 8.0, 0.9)
                    } else {
                        start(0.0, 1.0, 8.0, 0.9)
                    };
                    self.s.radio = if *on {
                        start(0.0, 0.0, 8.0, 1.0)
                    } else {
                        start(-0.6, 1.0, 8.0, 1.0)
                    };
                }
                Notice::Charger(plugged) => {
                    let value = level(&notice, data).0;
                    if *plugged {
                        self.s.bolt = start(0.0, 1.0, 13.0, 0.55);
                        self.s.level = start(0.0, value, 5.5, 1.0);
                    } else {
                        self.s.bolt = start(1.0, 0.0, 13.0, 0.55);
                        self.s.level = start(value, value, 5.5, 1.0);
                    }
                }
                Notice::Volume => {
                    let muted = if level(&notice, data).1 { 1.0 } else { 0.0 };
                    if other {
                        self.s.mark = start(muted, muted, 16.0, 1.0);
                    }
                }
                _ => {}
            }
        }
        if other && !matches!(notice, Notice::Charger(_)) {
            let value = level(&notice, data).0;
            self.s.level = Spring::tuned(value, value, now, 20.0, 0.9);
        }
        self.notice = notice;
        self.follow(data);
    }

    /// The services' values have changed under it.
    pub fn follow(&mut self, data: &Data) {
        let now = self.now();
        let wide = width(&self.notice, data);
        if (self.s.width.target() - wide).abs() > 0.5 {
            self.s.width.retarget(wide, now);
        }
        if self.notice.has_bar() {
            let (value, muted) = level(&self.notice, data);
            if (self.s.level.target() - value).abs() > 0.001 {
                self.s.level.retarget(value, now);
            }
            let muted = if muted { 1.0 } else { 0.0 };
            if (self.s.mark.target() - muted).abs() > 0.001 {
                self.s.mark.retarget(muted, now);
            }
        }
    }

    /// Tell the words once each time they change. iced has no way to a screen
    /// reader yet; this is where it will go.
    pub fn announce(&mut self, data: &Data) {
        let said = said(&self.notice, data);
        if said != self.said {
            if std::env::var_os("NEXUS_DEBUG_SEARCH").is_some() {
                eprintln!("nexus-shell: notice: {said}");
            }
            self.said = said;
        }
    }

    /// Head for `value` before the service says so.
    pub fn aim(&mut self, value: f64, muted: Option<bool>) {
        let now = self.now();
        self.s.level.retarget(value.clamp(0.0, 1.0), now);
        if let Some(muted) = muted {
            self.s.mark.retarget(if muted { 1.0 } else { 0.0 }, now);
        }
    }

    /// A small bump at the end of the range.
    pub fn bump(&mut self, up: bool) {
        let now = self.now();
        self.s.kick.kick(if up { 14.0 } else { -14.0 }, now);
    }

    pub fn leave(&mut self) {
        let now = self.now();
        self.leaving = true;
        self.s.show.retarget(0.0, now);
    }

    /// Whether frames are needed.
    pub fn animating(&self) -> bool {
        let now = self.now();
        let s = &self.s;
        if self.still {
            return !s.show.is_done(now);
        }
        [
            s.show, s.width, s.words, s.level, s.mark, s.plane, s.radio, s.bolt, s.kick,
        ]
        .iter()
        .any(|x| !x.is_done(now))
    }

    pub fn view<'a>(&'a self, data: &'a Data) -> Element<'a, Message> {
        let ui = data.ui;
        let now = self.now();
        let at = |s: Spring| {
            if self.still {
                s.target() as f32
            } else {
                s.value(now) as f32
            }
        };
        let s = &self.s;
        let shown = s.show.value(now) as f32;
        let top = self.notice.top();
        let alpha = (shown * if top { 2.2 } else { 1.2 }).clamp(0.0, 1.0);
        let ui = ui.faded(alpha);
        let solid = Color { a: 1.0, ..ui.ink() };
        let ground = Color {
            a: 1.0,
            ..ui.surface()
        };
        let p = Palette::new(solid, ground);
        let level = at(s.level).clamp(0.0, 1.0);
        let mark = at(s.mark).clamp(0.0, 1.0);
        let source = match &self.notice {
            Notice::Volume => art::speaker(level, mark, &p),
            Notice::Brightness(_) => art::sun(level, solid),
            Notice::Microphone(_) => art::microphone(mark, &p),
            Notice::Caps(_) => art::caps_lock(mark, solid, ground),
            Notice::Num(_) => art::num_lock(mark, solid, ground),
            Notice::Airplane(_) => art::plane(at(s.plane), at(s.radio), solid),
            Notice::Charger(plugged) => art::charger(level, at(s.bolt), *plugged, &p),
            Notice::Media => art::glyph_picture(
                match data.sys.media.active_player() {
                    Some(m) if m.status == nexus_system::media::Status::Playing => glyph::PLAY,
                    _ => glyph::PAUSE,
                },
                solid,
            ),
            Notice::Layout(_) => art::glyph_picture(glyph::GLOBE, solid),
            Notice::Said(_) => art::glyph_picture(glyph::JOIN, solid),
            Notice::KeyboardLight(_) => art::glyph_picture(glyph::KEYBOARD, solid),
        };
        let icon = art::picture(source, size::PILL_ICON, size::PILL_ICON, alpha);
        let (heading, under) = lines(&self.notice, data);
        let body: Element<'a, Message> = if self.notice.has_bar() {
            let (value, muted) = self::level(&self.notice, data);
            let fill = if muted {
                ui.color_of(ui.states().muted)
            } else {
                ui.accent()
            };
            let track = ui.color_of(ui.states().muted).scale_alpha(0.33);
            let bar = |width: Length, color: Color| {
                container(Space::new())
                    .width(width)
                    .height(size::BAR_HEIGHT)
                    .style(move |_| container::Style {
                        background: Some(color.into()),
                        border: iced::border::rounded(size::BAR_HEIGHT / 2.0),
                        ..container::Style::default()
                    })
            };
            // The bump moves the bar a little.
            let kick = (at(s.kick) * 9.0).clamp(-8.0, 8.0);
            let part = ((level * 1000.0) as u16).max(1);
            let filled = row![
                bar(Length::FillPortion(part), fill),
                Space::new().width(Length::FillPortion((1000 - part.min(999)).max(1)))
            ];
            row![
                container(stack![bar(Length::Fill, track), filled])
                    .padding(iced::Padding {
                        left: 8.0 + kick,
                        right: 8.0 - kick,
                        ..iced::Padding::ZERO
                    })
                    .width(Length::Fill),
                text(format!("{}", (value * 100.0).round()))
                    .size(15)
                    .font(nexus_ui::bold())
                    .color(ui.ink())
                    .width(30)
                    .align_x(Alignment::End)
            ]
            .spacing(6)
            .align_y(Alignment::Center)
            .into()
        } else {
            let words = at(s.words).clamp(0.0, 1.0);
            let ui = ui.faded(words);
            let line = |t: String, size: f32| {
                text(t)
                    .size(size)
                    .shaping(text::Shaping::Advanced)
                    .wrapping(text::Wrapping::None)
            };
            let mut lines = column![
                line(heading, HEADING)
                    .font(nexus_ui::bold())
                    .color(ui.ink())
            ];
            if !under.is_empty() {
                lines = lines.push(line(under, UNDER).color(ui.mute()));
            }
            pin(container(lines).center_y(Length::Fill))
                .width(Length::Fill)
                .height(Length::Fill)
                .position(Point::new(0.0, (1.0 - words) * 9.0))
                .into()
        };
        // Grows out of the top edge, or rises a little from below.
        let grown = shown.clamp(0.0, 1.1);
        let (mut w, mut h) = (at(s.width), size::PILL_HEIGHT);
        let moving = !self.still;
        let mut y = if top {
            MARGIN - 4.0
        } else {
            HEIGHT as f32 - MARGIN - 4.0 - h
        };
        if moving && top {
            w = size::PILL_HEIGHT + (w - size::PILL_HEIGHT) * grown;
            y -= (1.0 - shown) * 84.0;
        } else if moving {
            let scale = 0.92 + 0.08 * shown.clamp(0.0, 1.0);
            w *= scale;
            h *= scale;
            y += (1.0 - shown) * 30.0;
        }
        let shadow = Shadow {
            color: Color::from_rgba(0.0, 0.0, 0.0, if ui.dark { 0.45 } else { 0.25 } * alpha),
            offset: Vector::new(0.0, 5.0),
            blur_radius: 16.0,
        };
        let edge = ui.ink().scale_alpha(0.1);
        let fill = ui.surface();
        let pill = container(
            row![icon, body]
                .spacing(GAP)
                .align_y(Alignment::Center)
                .height(Length::Fill),
        )
        .padding(iced::Padding {
            left: LEFT,
            right: RIGHT,
            ..iced::Padding::ZERO
        })
        .width(w)
        .height(h)
        .clip(true)
        .style(move |_| container::Style {
            background: Some(fill.into()),
            border: iced::Border {
                radius: size::PILL_RADIUS.into(),
                width: 1.0,
                color: edge,
            },
            shadow,
            ..container::Style::default()
        });
        pin(pill)
            .width(Length::Fill)
            .height(Length::Fill)
            .position(Point::new((WIDTH as f32 - w) / 2.0, y))
            .into()
    }
}

/// The notice in words, for the log and for screen readers.
fn said(notice: &Notice, data: &Data) -> String {
    let (heading, under) = words(notice, data);
    if under.is_empty() {
        heading
    } else {
        format!("{heading}. {under}")
    }
}
