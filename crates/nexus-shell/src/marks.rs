//! The in-use marks: a capsule left of the status icons while a camera, a
//! microphone, the screen or the location is in use, and the menu behind it.
//! Both are surfaces of their own, `nexus-mark`, which the window manager
//! leaves out of everything that is captured. The capsule stays while its menu
//! is open.

use crate::{
    app::{Data, Message},
    ext::{self, Ext},
    surfaces::{self, TOP_BAR},
};
use iced::{
    Alignment, Color, Element, Length, Padding, Rectangle, Size, Task as Do,
    advanced::{Layout, Widget, layout, renderer, widget::Tree},
    keyboard::{Key, Modifiers, key::Named},
    mouse,
    widget::{Space, button, column, container, mouse_area, row, stack, text},
    window,
};
use nexus_portal::inuse::{self, Action, Kind, Past, Use};
use nexus_ui::{Ui, glyph, motion::Appear, nav::Ring};
use std::{
    collections::HashMap,
    sync::Mutex,
    time::{Duration, Instant},
};

const CAMERA: &str = "<rect x='3' y='6.5' width='12.5' height='11' rx='2.5' fill='#000'/>\
    <path d='M17.8 10.800l3.200-2v6.400l-3.200-2z' fill='#000'/>";
const MICROPHONE: &str = "<rect x='9' y='3' width='6' height='11' rx='3' fill='#000'/>\
    <path d='M5.500 11.500a6.500 6.500 0 0 0 13 0M12 18v3'/>";
const SCREEN: &str = "<rect x='3' y='4' width='18' height='13' rx='2'/>\
    <path d='M8.500 21h7M12 13.500V8M9.500 10.200L12 7.700l2.500 2.500'/>";
const LOCATION: &str = "<path d='M20.500 3.500L3.500 10.500l7 3 3 7z' fill='#000'/>";

const HEIGHT: f32 = 28.0;
const SIGN: f32 = 18.0;
const GAP: f32 = 5.0;
/// Left and right in the capsule.
const SIDE: f32 = 10.0;
/// The live dot, and the room it takes.
const LIVE: f32 = 8.0;
const LIVE_ROOM: f32 = LIVE + 7.0;
const DOT: u32 = 10;
/// Room for the recording's time, and for its stop button.
const TIME: f32 = 44.0;
const STOP: f32 = 22.0;
/// The dot fades three times when something starts, then rests: nothing is
/// drawn while nothing changes.
const PULSE: f32 = 1.6;
const PULSES: f32 = 3.0;

/// The menu.
const WIDTH: f32 = 360.0;
const PADDING: f32 = 20.0;
const ICON: f32 = 32.0;
const BUTTON: f32 = 84.0;

const RED: Color = Color::from_rgb8(0xD9, 0x33, 0x30);

#[derive(Debug, Clone)]
pub enum Msg {
    /// Open or close the list on this output.
    Toggle(String),
    Close,
    Do(Action),
}

/// The colour of a sign on dark ground, or a deeper one for light ground.
fn colour(kind: Kind, dark: bool) -> Color {
    let (bright, deep) = match kind {
        Kind::Screen => ([0xFF, 0x8A, 0x83], [0xC0, 0x2B, 0x28]),
        Kind::Camera => ([0x63, 0xD6, 0x9E], [0x17, 0x74, 0x43]),
        Kind::Microphone => ([0xFF, 0xB8, 0x4D], [0x94, 0x58, 0x00]),
        Kind::Location => ([0x8A, 0xC0, 0xFF], [0x1F, 0x63, 0xB5]),
    };
    let [r, g, b] = if dark { bright } else { deep };
    Color::from_rgb8(r, g, b)
}

fn sign(kind: Kind, muted: bool, dark: bool, alpha: f32) -> Element<'static, Message> {
    let parts = match kind {
        Kind::Camera => CAMERA,
        Kind::Microphone => MICROPHONE,
        Kind::Screen => SCREEN,
        Kind::Location => LOCATION,
    };
    let ink = match (muted, dark) {
        (true, true) => Color::from_rgb8(0xA9, 0xBB, 0xB4),
        (true, false) => Color::from_rgb8(0x5A, 0x69, 0x64),
        _ => colour(kind, dark),
    };
    glyph::parts(parts, muted, SIGN, ink.scale_alpha(alpha)).into()
}

/// The kind only in use by what hears nothing.
fn all_muted(uses: &[Use], kind: Kind) -> bool {
    uses.iter().filter(|u| u.kind == kind).all(|u| u.muted)
}

/// The one thing a line offers, and its name. What cannot be stopped alone says
/// so: "Close app".
fn offer(u: &Use) -> Option<(&'static str, bool, &Action)> {
    let action = u.actions.first()?;
    let (label, ends) = match action {
        Action::StopSharing { .. } | Action::StopRecording | Action::StopCasting => ("Stop", true),
        Action::Mute { muted: false, .. } => ("Mute", false),
        Action::Mute { muted: true, .. } => ("Unmute", false),
        Action::Close { .. } => ("Close app", true),
        Action::Refuse { .. } => ("Block", true),
        Action::Disconnect => ("Disconnect", true),
    };
    Some((label, ends, action))
}

/// One group for each program, in the order they began.
fn programs(uses: &[Use]) -> Vec<Vec<&Use>> {
    let mut all: Vec<Vec<&Use>> = Vec::new();
    for u in uses {
        match all
            .iter_mut()
            .find(|g| g[0].app_id == u.app_id && g[0].name == u.name)
        {
            Some(group) => group.push(u),
            None => all.push(vec![u]),
        }
    }
    all
}

/// The kinds in use, the most important first.
fn kinds(uses: &[Use]) -> Vec<Kind> {
    [Kind::Screen, Kind::Camera, Kind::Microphone, Kind::Location]
        .into_iter()
        .filter(|k| uses.iter().any(|u| u.kind == *k))
        .collect()
}

/// The capsule with only the dot and the signs.
fn icons_width(n: usize) -> f32 {
    SIDE * 2.0 + LIVE_ROOM + n as f32 * (SIGN + GAP) - GAP
}

/// What one output's mark surface looks like.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shape {
    /// Width, and distance from the right edge.
    Pill(u32, i32),
    Dot,
    /// The menu; beside the pill, never in its place.
    List,
}

struct Surface {
    output: String,
    id: window::Id,
    shape: Shape,
}

#[derive(Default)]
pub struct Marks {
    pub uses: Vec<Use>,
    /// Somebody at this computer from another one; also among `uses`.
    remote: Option<Use>,
    surfaces: Vec<Surface>,
    /// Distance of each top bar's slot from the right edge.
    slots: HashMap<String, i32>,
    /// The newest kind, named for a moment beside the icons.
    fresh: Option<(Kind, u64)>,
    serial: u64,
    /// Numbers the clock of the recording's time, so that only one runs.
    clock: u64,
    open: Option<String>,
    ring: Ring,
    past: Vec<Past>,
    appear: Option<Appear>,
    /// When the live dot began to fade.
    pulse: Option<Instant>,
}

impl Marks {
    /// Start watching; changes come back as [`Ext::InUse`].
    pub fn watch() {
        inuse::watch(|uses| ext::send(Ext::InUse(uses)));
    }

    /// Another computer connected from `from`, or left.
    pub fn set_remote(&mut self, from: Option<String>, reduce: bool) {
        let remote = from.map(|from| Use {
            kind: Kind::Screen,
            key: "remote".into(),
            app_id: "org.nexusos.Settings".into(),
            name: format!("Connected from {from}"),
            pid: 0,
            since: inuse::now(),
            target: String::new(),
            muted: false,
            actions: vec![Action::Disconnect],
        });
        let mut uses = self.uses.clone();
        uses.retain(|u| !u.actions.contains(&Action::Disconnect));
        self.remote = remote;
        self.set(uses, reduce);
    }

    pub fn set(&mut self, mut uses: Vec<Use>, reduce: bool) {
        let before = kinds(&self.uses);
        uses.retain(|u| !u.actions.contains(&Action::Disconnect));
        uses.extend(self.remote.clone());
        self.uses = uses;
        if let Some(&new) = kinds(&self.uses).iter().find(|k| !before.contains(k)) {
            self.serial += 1;
            self.fresh = Some((new, self.serial));
            ext::after(3000, Ext::MarkShrink(self.serial));
            self.appear = Some(Appear::new(
                nexus_motion::motion::MENU,
                nexus_ui::motion::policy(reduce),
            ));
            self.pulse = (!reduce).then(Instant::now);
        }
        if self.uses.is_empty() {
            self.fresh = None;
        }
        if self.recording().is_some() {
            self.clock += 1;
            ext::after(1000, Ext::MarkTick(self.clock));
        }
        if self.open.is_some() {
            self.past = inuse::history();
            self.ring = Ring::default();
        }
    }

    /// Whether frames are needed.
    pub fn animating(&self) -> bool {
        self.appear.is_some_and(|a| !a.done())
            || self
                .pulse
                .is_some_and(|p| p.elapsed() < Duration::from_secs_f32(PULSE * PULSES))
    }

    /// How bright the live dot is now.
    fn live(&self) -> f32 {
        let at = self.pulse.map_or(PULSES, |p| p.elapsed().as_secs_f32() / PULSE);
        if at >= PULSES {
            return 1.0;
        }
        0.65 + 0.35 * (at * std::f32::consts::TAU).cos()
    }

    /// A camera or microphone is in use, as in a call.
    pub fn in_call(&self) -> bool {
        self.uses
            .iter()
            .any(|u| matches!(u.kind, Kind::Camera | Kind::Microphone))
    }

    /// Somebody else sees the screen, or it is being recorded.
    pub fn screen_is_seen(&self) -> bool {
        self.uses.iter().any(|u| u.kind == Kind::Screen)
    }

    pub fn recording(&self) -> Option<u64> {
        self.uses
            .iter()
            .find(|u| u.actions.contains(&Action::StopRecording))
            .map(|u| u.since)
    }

    /// A second of the recording has passed; false once it has ended.
    pub fn tick(&mut self, clock: u64) -> bool {
        let on = clock == self.clock && self.recording().is_some();
        if on {
            ext::after(1000, Ext::MarkTick(clock));
        }
        on
    }

    pub fn shrink(&mut self, serial: u64) {
        if self.fresh.is_some_and(|f| f.1 == serial) {
            self.fresh = None;
        }
    }

    pub fn slot(&mut self, output: String, right: i32) {
        self.slots.insert(output, right);
    }

    /// The room the top bar keeps free for the pill.
    pub fn slot_width(&self) -> f32 {
        if self.uses.is_empty() {
            0.0
        } else {
            icons_width(kinds(&self.uses).len())
        }
    }

    pub fn owns(&self, id: window::Id) -> bool {
        self.surfaces.iter().any(|s| s.id == id)
    }

    pub fn is_open(&self) -> bool {
        self.open.is_some()
    }

    pub fn toggle(&mut self, output: String) {
        self.open = match &self.open {
            Some(_) => None,
            None => {
                self.past = inuse::history();
                self.ring = Ring::default();
                Some(output)
            }
        };
    }

    pub fn close(&mut self) {
        self.open = None;
    }

    fn shape(&self, output: &str, full: bool) -> Option<Shape> {
        if self.uses.is_empty() {
            return None;
        }
        if full {
            return Some(Shape::Dot);
        }
        let label = self
            .fresh
            .map_or(0.0, |(k, _)| k.word().len() as f32 * 8.0 + 8.0);
        let time = self.recording().map_or(0.0, |_| TIME + STOP + GAP);
        let width = icons_width(kinds(&self.uses).len()) + label + time;
        let right = self.slots.get(output).copied().unwrap_or(8);
        Some(Shape::Pill(width as u32, right))
    }

    /// Make the surfaces match. `outputs` are (name, a window covers it).
    pub fn sync(&mut self, outputs: &[(String, bool)]) -> Do<Message> {
        let mut tasks = Vec::new();
        let want: Vec<(String, Shape)> = outputs
            .iter()
            .flat_map(|(name, full)| {
                let list = (self.open.as_ref() == Some(name)).then_some(Shape::List);
                [self.shape(name, *full), list]
                    .into_iter()
                    .flatten()
                    .map(|shape| (name.clone(), shape))
            })
            .collect();
        self.surfaces.retain(|s| {
            // The menu is another kind of surface than the pill.
            let keep = want
                .iter()
                .any(|(o, w)| *o == s.output && (*w == Shape::List) == (s.shape == Shape::List));
            if !keep {
                tasks.push(Do::done(Message::RemoveWindow(s.id)));
            }
            keep
        });
        for (output, shape) in want {
            match self
                .surfaces
                .iter_mut()
                .find(|s| s.output == output && (s.shape == Shape::List) == (shape == Shape::List))
            {
                Some(s) if s.shape == shape => {}
                Some(s) => {
                    s.shape = shape;
                    let (size, margin) = match shape {
                        Shape::Pill(w, right) => (
                            (w, HEIGHT as u32),
                            (((TOP_BAR - HEIGHT as u32) / 2) as i32, right, 0, 0),
                        ),
                        Shape::Dot => ((DOT, DOT), (6, 6, 0, 0)),
                        Shape::List => continue,
                    };
                    tasks.push(Do::done(Message::SizeChange { id: s.id, size }));
                    tasks.push(Do::done(Message::MarginChange { id: s.id, margin }));
                }
                None => {
                    let settings = match shape {
                        Shape::Pill(w, right) => surfaces::mark(
                            &output,
                            (w, HEIGHT as u32),
                            (((TOP_BAR - HEIGHT as u32) / 2) as i32, right),
                        ),
                        Shape::Dot => surfaces::mark(&output, (DOT, DOT), (6, 6)),
                        Shape::List => surfaces::mark_list(&output),
                    };
                    let id = window::Id::unique();
                    tasks.push(Do::done(Message::NewLayerShell { settings, id }));
                    self.surfaces.push(Surface { output, id, shape });
                }
            }
        }
        Do::batch(tasks)
    }

    /// The buttons of the list, in the order the keyboard walks them.
    fn controls(&self) -> Vec<Msg> {
        programs(&self.uses)
            .iter()
            .flatten()
            .filter_map(|u| Some(Msg::Do(offer(u)?.2.clone())))
            .collect()
    }

    pub fn key(&mut self, key: &Key, modifiers: Modifiers) -> Option<Msg> {
        let controls = self.controls();
        match key {
            Key::Named(Named::Escape) => Some(Msg::Close),
            Key::Named(Named::Enter | Named::Space) => controls.get(self.ring.at?).cloned(),
            _ => {
                self.ring.key(key, modifiers, controls.len(), 1);
                None
            }
        }
    }

    pub fn view<'a>(&'a self, data: &'a Data, id: window::Id) -> Element<'a, Message> {
        let Some(surface) = self.surfaces.iter().find(|s| s.id == id) else {
            return Space::new().into();
        };
        let toggle = Message::Marks(Msg::Toggle(surface.output.clone()));
        match surface.shape {
            Shape::Dot => {
                let fill = kinds(&self.uses)
                    .first()
                    .map_or(Color::TRANSPARENT, |k| colour(*k, true));
                mouse_area(
                    container(Space::new().width(Length::Fill).height(Length::Fill)).style(
                        move |_| container::Style {
                            background: Some(fill.into()),
                            border: iced::border::rounded(DOT as f32 / 2.0)
                                .width(1.5)
                                .color(Color::BLACK.scale_alpha(0.55)),
                            ..container::Style::default()
                        },
                    ),
                )
                .on_press(toggle)
                .into()
            }
            Shape::Pill(..) => {
                let open = self.open.as_deref() == Some(surface.output.as_str());
                self.pill(data.ui, toggle, open)
            }
            Shape::List => self.list(data),
        }
    }

    fn pill(&self, ui: Ui, toggle: Message, open: bool) -> Element<'_, Message> {
        let alpha = self.appear.map_or(1.0, |a| a.alpha());
        let live = Color::from_rgb8(0xFF, 0x5A, 0x52).scale_alpha(alpha * self.live());
        let live = container(Space::new().width(LIVE).height(LIVE)).style(move |_| {
            container::Style {
                background: Some(live.into()),
                border: iced::border::rounded(LIVE / 2.0),
                ..container::Style::default()
            }
        });
        let words = |words: String| {
            text(words)
                .size(13)
                .font(nexus_ui::bold())
                .wrapping(text::Wrapping::None)
                .color(ui.rail_ink())
        };
        let mut content = row![container(live).width(LIVE_ROOM)].align_y(Alignment::Center);
        if let Some((kind, _)) = self.fresh {
            content = content.push(words(kind.word().to_owned()));
        }
        content = content.push(Space::new().width(Length::Fill));
        if let Some(since) = self.recording() {
            let secs = inuse::now().saturating_sub(since);
            let square = container(Space::new())
                .width(8)
                .height(8)
                .style(|_| container::Style {
                    background: Some(Color::WHITE.into()),
                    ..container::Style::default()
                });
            let stop = container(square)
                .center_x(STOP)
                .center_y(STOP)
                .style(|_| container::Style {
                    background: Some(RED.into()),
                    border: iced::border::rounded(STOP / 2.0),
                    ..container::Style::default()
                });
            content = content
                .push(container(words(format!("{}:{:02}", secs / 60, secs % 60))).center_x(TIME))
                .push(mouse_area(stop).on_press(Message::Marks(Msg::Do(Action::StopRecording))))
                .push(Space::new().width(GAP));
        }
        let mut signs = row![].spacing(GAP).align_y(Alignment::Center);
        for kind in kinds(&self.uses) {
            signs = signs.push(sign(kind, all_muted(&self.uses, kind), true, alpha));
        }
        let fill = ui.in_rail_hue(0x2C_5146).scale_alpha(alpha);
        let ring = if open { ui.accent() } else { Color::TRANSPARENT };
        let pill = container(content.push(signs))
            .padding([0.0, SIDE])
            .width(Length::Fill)
            .center_y(Length::Fill)
            .style(move |_| container::Style {
                background: Some(fill.into()),
                border: iced::border::rounded(HEIGHT / 2.0).width(2).color(ring),
                ..container::Style::default()
            });
        mouse_area(pill)
            .on_press(toggle)
            .interaction(mouse::Interaction::Pointer)
            .into()
    }

    fn list<'a>(&'a self, data: &'a Data) -> Element<'a, Message> {
        let ui = data.ui;
        // Where every text begins, and how much of it fits.
        let from = ICON + 12.0;
        let room = WIDTH - PADDING * 2.0 - from;
        let fitted = |words: &str, size: f32, font: iced::Font, room: f32| {
            text(crate::notice::fitted(words.to_owned(), size, font, room))
                .size(size)
                .font(font)
                .wrapping(text::Wrapping::None)
        };
        let clock = if data.settings.clock.h24 {
            "%H:%M"
        } else {
            "%-I:%M %p"
        };
        let only = self.controls().len() == 1;
        let mut at = 0;
        let mut body = column![].spacing(16);
        for (i, group) in programs(&self.uses).into_iter().enumerate() {
            if i > 0 {
                body = body.push(ui.rule());
            }
            let first = group[0];
            let since = group.iter().map(|u| u.since).min().unwrap_or_default();
            let since = chrono::DateTime::from_timestamp(since as i64, 0)
                .map(|t| t.with_timezone(&chrono::Local))
                .map_or_else(String::new, |t| format!("since {}", t.format(clock)));
            let mut lines = column![
                row![
                    data.icons.get(&first.app_id).view(ICON, ui.alpha),
                    fitted(&first.name, 15.0, nexus_ui::bold(), room - 96.0).width(Length::Fill),
                    ui.muted(since).size(12).wrapping(text::Wrapping::None),
                ]
                .spacing(12)
                .align_y(Alignment::Center)
            ]
            .spacing(4);
            for u in group {
                let offered = offer(u);
                let room = room - offered.map_or(0.0, |_| BUTTON + 12.0);
                let detail = match (u.muted, u.target.is_empty()) {
                    (true, true) => "Muted".to_owned(),
                    (true, false) => format!("Muted, {}", u.target),
                    (false, _) => u.target.clone(),
                };
                let medium = nexus_ui::weight(iced::font::Weight::Medium);
                let mut words = column![fitted(u.kind.word(), 14.0, medium, room)].spacing(2);
                if !detail.is_empty() {
                    words = words.push(fitted(&detail, 12.0, nexus_ui::ui_font(), room).color(ui.mute()));
                }
                let mut line = row![
                    container(sign(u.kind, u.muted, ui.dark, ui.alpha)).center_x(ICON),
                    container(words).width(Length::Fill).clip(true),
                ]
                .spacing(12)
                .align_y(Alignment::Center);
                if let Some((label, ends, action)) = offered {
                    line = line.push(self.offered(ui, label, ends, only, action.clone(), at));
                    at += 1;
                }
                lines = lines.push(container(line).center_y(52));
            }
            body = body.push(lines);
        }
        if self.uses.is_empty() {
            body = body.push(ui.muted("Nothing is in use."));
        }
        let lately: Vec<&Past> = self
            .past
            .iter()
            .filter(|p| {
                !self
                    .uses
                    .iter()
                    .any(|u| u.kind == p.kind && u.name == p.name)
            })
            .take(4)
            .collect();
        if !lately.is_empty() {
            let mut list = column![ui.muted("Used lately").size(12), Space::new().height(4)];
            for p in lately {
                let ago = inuse::now().saturating_sub(p.ended) / 60;
                let ago = match ago {
                    0 => "just now".to_owned(),
                    1..60 => format!("{ago} min ago"),
                    _ => format!("{} h ago", ago / 60),
                };
                list = list.push(
                    container(
                        row![
                            container(sign(p.kind, false, ui.dark, ui.alpha * 0.8)).center_x(ICON),
                            fitted(&p.name, 13.0, nexus_ui::ui_font(), room - 90.0)
                                .width(Length::Fill),
                            ui.muted(ago).size(12).wrapping(text::Wrapping::None),
                        ]
                        .spacing(12)
                        .align_y(Alignment::Center),
                    )
                    .center_y(28),
                );
            }
            body = body.push(ui.rule()).push(list);
        }
        let ink = ui.ink();
        let title = text("In use now").size(17).font(nexus_ui::bold());
        let panel = ui
            .panel(column![title, body].spacing(16).padding(PADDING), 16.0)
            .width(WIDTH);
        let panel = container(mouse_area(panel).on_press(Message::Ignore)).style(move |_| {
            container::Style {
                text_color: Some(ink),
                ..container::Style::default()
            }
        });
        // A press anywhere else closes it, on the capsule too.
        let ground = mouse_area(Space::new().width(Length::Fill).height(Length::Fill))
            .on_press(Message::Marks(Msg::Close));
        stack![
            ground,
            container(panel)
                .align_right(Length::Fill)
                .padding(Padding {
                    top: TOP_BAR as f32 + 6.0,
                    right: 8.0,
                    ..Padding::ZERO
                })
        ]
        .into()
    }

    /// The button of a line. What ends something is red only under the pointer
    /// or the keyboard, or when it is the only one.
    fn offered(
        &self,
        ui: Ui,
        label: &'static str,
        ends: bool,
        only: bool,
        action: Action,
        at: usize,
    ) -> Element<'static, Message> {
        let focused = self.ring.is(at);
        let label = container(
            text(label)
                .size(13)
                .font(nexus_ui::weight(iced::font::Weight::Medium))
                .wrapping(text::Wrapping::None),
        )
        .center(Length::Fill);
        button(label)
            .padding(0)
            .width(BUTTON)
            .height(32)
            .on_press(Message::Marks(Msg::Do(action)))
            .style(move |_, status| {
                let over = matches!(status, button::Status::Hovered | button::Status::Pressed);
                let red = ends && (only || over || focused);
                button::Style {
                    background: Some(if red { ui.color_of(RED) } else { ui.line() }.into()),
                    text_color: if red { ui.color_of(Color::WHITE) } else { ui.ink() },
                    border: iced::border::rounded(8)
                        .width(if focused || (over && !red) { 2 } else { 0 })
                        .color(if focused { ui.ink() } else { ui.mute() }),
                    ..button::Style::default()
                }
            })
            .into()
    }
}

/// An empty place in the top bar that says where it is, so that the pill's own
/// surface can be put over it.
pub struct Slot {
    pub output: String,
    pub output_width: f32,
    pub width: f32,
}

fn told(output: &str, right: i32) -> bool {
    static SEEN: Mutex<Vec<(String, i32)>> = Mutex::new(Vec::new());
    let Ok(mut seen) = SEEN.lock() else {
        return false;
    };
    match seen.iter_mut().find(|s| s.0 == output) {
        Some(s) if s.1 == right => true,
        Some(s) => {
            s.1 = right;
            false
        }
        None => {
            seen.push((output.to_owned(), right));
            false
        }
    }
}

impl<M, T, R: renderer::Renderer> Widget<M, T, R> for Slot {
    fn size(&self) -> Size<Length> {
        Size::new(Length::Fixed(self.width), Length::Fixed(HEIGHT))
    }

    fn layout(&mut self, _: &mut Tree, _: &R, limits: &layout::Limits) -> layout::Node {
        layout::Node::new(limits.resolve(self.width, HEIGHT, Size::ZERO))
    }

    fn draw(
        &self,
        _: &Tree,
        _: &mut R,
        _: &T,
        _: &renderer::Style,
        layout: Layout<'_>,
        _: mouse::Cursor,
        _: &Rectangle,
    ) {
        let bounds = layout.bounds();
        let right = (self.output_width - bounds.x - bounds.width).round() as i32;
        if self.width > 0.0 && !told(&self.output, right) {
            ext::send(Ext::MarkSlot(self.output.clone(), right));
        }
    }
}
