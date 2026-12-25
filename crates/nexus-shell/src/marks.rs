//! The in-use marks: a small pill left of the status icons while a camera, a
//! microphone, the screen or the location is in use, and the list behind it.
//! The pill is a surface of its own, `nexus-mark`, which the window manager
//! leaves out of everything that is captured.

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
    widget::{Space, column, container, mouse_area, row, text},
    window,
};
use nexus_portal::inuse::{self, Action, Kind, Past, Use};
use nexus_ui::{Kind as Button, Ui, glyph, motion::Appear, nav::Ring};
use std::{collections::HashMap, sync::Mutex};

const CAMERA: &str = "M4 7h11v10H4zM15 10.500l5-3v9l-5-3";
const PIN: &str =
    "M12 21s-7-6.500-7-12a7 7 0 0 1 14 0c0 5.500-7 12-7 12zM12 7a2.500 2.500 0 1 0 .01 0z";

const HEIGHT: f32 = 28.0;
const CHIP: f32 = 22.0;
const GAP: f32 = 4.0;
const DOT: u32 = 10;
/// Room for the recording's time.
const TIME: f32 = 44.0;

#[derive(Debug, Clone)]
pub enum Msg {
    /// Open or close the list on this output.
    Toggle(String),
    Close,
    Do(Action),
}

fn colour(kind: Kind) -> Color {
    match kind {
        Kind::Camera | Kind::Microphone => Color::from_rgb8(0x1F, 0x8F, 0x52),
        Kind::Screen => Color::from_rgb8(0xD9, 0x33, 0x30),
        Kind::Location => Color::from_rgb8(0x2B, 0x73, 0xC7),
    }
}

fn symbol(kind: Kind) -> &'static str {
    match kind {
        Kind::Camera => CAMERA,
        Kind::Microphone => glyph::MIC,
        Kind::Screen => glyph::MONITOR,
        Kind::Location => PIN,
    }
}

/// The kinds in use, the most important first.
fn kinds(uses: &[Use]) -> Vec<Kind> {
    [Kind::Screen, Kind::Camera, Kind::Microphone, Kind::Location]
        .into_iter()
        .filter(|k| uses.iter().any(|u| u.kind == *k))
        .collect()
}

fn icons_width(n: usize) -> f32 {
    n as f32 * (CHIP + GAP) + GAP
}

/// What one output's mark surface looks like.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shape {
    /// Width, and distance from the right edge.
    Pill(u32, i32),
    Dot,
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
    pub appear: Option<Appear>,
}

impl Marks {
    /// Start watching; changes come back as [`Ext::InUse`].
    pub fn watch() {
        inuse::watch(|uses| ext::send(Ext::InUse(uses)));
    }

    pub fn set(&mut self, uses: Vec<Use>, reduce: bool) {
        let before = kinds(&self.uses);
        self.uses = uses;
        if let Some(&new) = kinds(&self.uses).iter().find(|k| !before.contains(k)) {
            self.serial += 1;
            self.fresh = Some((new, self.serial));
            ext::after(3000, Ext::MarkShrink(self.serial));
            self.appear = Some(Appear::new(
                nexus_motion::motion::MENU,
                nexus_ui::motion::policy(reduce),
            ));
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

    /// When the screen recording began.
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
        if self.open.as_deref() == Some(output) {
            return Some(Shape::List);
        }
        if self.uses.is_empty() {
            return None;
        }
        if full {
            return Some(Shape::Dot);
        }
        let label = self
            .fresh
            .map_or(0.0, |(k, _)| k.word().len() as f32 * 8.0 + 14.0);
        let time = self.recording().map_or(0.0, |_| TIME + CHIP + GAP);
        let width = icons_width(kinds(&self.uses).len()) + label + time;
        let right = self.slots.get(output).copied().unwrap_or(8);
        Some(Shape::Pill(width as u32, right))
    }

    /// Make the surfaces match. `outputs` are (name, a window covers it).
    pub fn sync(&mut self, outputs: &[(String, bool)]) -> Do<Message> {
        let mut tasks = Vec::new();
        let want: Vec<(String, Shape)> = outputs
            .iter()
            .filter_map(|(name, full)| Some((name.clone(), self.shape(name, *full)?)))
            .collect();
        self.surfaces.retain(|s| {
            // The list is another kind of surface than the pill.
            let keep = want
                .iter()
                .any(|(o, w)| *o == s.output && (*w == Shape::List) == (s.shape == Shape::List));
            if !keep {
                tasks.push(Do::done(Message::RemoveWindow(s.id)));
            }
            keep
        });
        for (output, shape) in want {
            match self.surfaces.iter_mut().find(|s| s.output == output) {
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
        let mut all: Vec<Msg> = self
            .uses
            .iter()
            .flat_map(|u| u.actions.iter().cloned().map(Msg::Do))
            .collect();
        all.push(Msg::Close);
        all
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
                    .map_or(Color::TRANSPARENT, |k| colour(*k));
                mouse_area(
                    container(Space::new().width(Length::Fill).height(Length::Fill)).style(
                        move |_| container::Style {
                            background: Some(fill.into()),
                            border: iced::border::rounded(DOT as f32 / 2.0),
                            ..container::Style::default()
                        },
                    ),
                )
                .on_press(toggle)
                .into()
            }
            Shape::Pill(..) => self.pill(data.ui, toggle),
            Shape::List => self.list(data),
        }
    }

    fn pill(&self, ui: Ui, toggle: Message) -> Element<'_, Message> {
        let alpha = self.appear.map_or(1.0, |a| a.alpha());
        let mut line = row![].spacing(GAP).align_y(Alignment::Center);
        for kind in kinds(&self.uses) {
            let fill = colour(kind).scale_alpha(alpha);
            line = line.push(
                container(glyph::line(
                    symbol(kind),
                    14.0,
                    Color::WHITE.scale_alpha(alpha),
                ))
                .center_x(CHIP)
                .center_y(CHIP)
                .style(move |_| container::Style {
                    background: Some(fill.into()),
                    border: iced::border::rounded(CHIP / 2.0),
                    ..container::Style::default()
                }),
            );
        }
        let mut content = row![].align_y(Alignment::Center);
        if let Some((kind, _)) = self.fresh {
            content = content.push(
                container(
                    text(kind.word())
                        .size(13)
                        .font(nexus_ui::bold())
                        .color(ui.rail_ink()),
                )
                .padding(Padding {
                    left: 8.0,
                    right: 2.0,
                    ..Padding::ZERO
                }),
            );
        }
        if let Some(since) = self.recording() {
            let secs = inuse::now().saturating_sub(since);
            let time = text(format!("{}:{:02}", secs / 60, secs % 60))
                .size(13)
                .font(nexus_ui::bold())
                .color(ui.rail_ink());
            let square = container(Space::new())
                .width(8)
                .height(8)
                .style(|_| container::Style {
                    background: Some(Color::WHITE.into()),
                    ..container::Style::default()
                });
            let stop = container(square)
                .center_x(CHIP)
                .center_y(CHIP)
                .style(|_| container::Style {
                    background: Some(colour(Kind::Screen).into()),
                    border: iced::border::rounded(CHIP / 2.0),
                    ..container::Style::default()
                });
            content = content
                .push(container(time).center_x(TIME))
                .push(mouse_area(stop).on_press(Message::Marks(Msg::Do(Action::StopRecording))));
        }
        let rail = ui.rail();
        let pill = container(content.push(line))
            .padding([0.0, GAP])
            .center_y(Length::Fill)
            .style(move |_| container::Style {
                background: Some(rail.into()),
                border: iced::border::rounded(HEIGHT / 2.0),
                ..container::Style::default()
            });
        container(
            mouse_area(pill)
                .on_press(toggle)
                .interaction(mouse::Interaction::Pointer),
        )
        .align_right(Length::Fill)
        .height(Length::Fill)
        .into()
    }

    fn list<'a>(&'a self, data: &'a Data) -> Element<'a, Message> {
        let ui = data.ui;
        let mut at = 0;
        let mut button = |label: &'static str, kind, message: Msg| {
            let focused = self.ring.is(at);
            at += 1;
            ui.button(label, kind, Some(Message::Marks(message)), focused)
        };
        let mut rows = column![].spacing(14);
        for u in &self.uses {
            let since = chrono::DateTime::from_timestamp(u.since as i64, 0)
                .map(|t| t.with_timezone(&chrono::Local))
                .map_or_else(String::new, |t| {
                    format!(
                        " since {}",
                        t.format(if data.settings.clock.h24 {
                            "%H:%M"
                        } else {
                            "%-I:%M %p"
                        })
                    )
                });
            let what = if u.target.is_empty() {
                format!("{}{since}", u.kind.word())
            } else {
                format!("{}{since}: {}", u.kind.word(), u.target)
            };
            let fill = colour(u.kind);
            let chip = container(glyph::line(symbol(u.kind), 14.0, Color::WHITE))
                .center_x(CHIP)
                .center_y(CHIP)
                .style(move |_| container::Style {
                    background: Some(fill.into()),
                    border: iced::border::rounded(CHIP / 2.0),
                    ..container::Style::default()
                });
            let head = row![
                data.icons.get(&u.app_id).view(28.0, ui.alpha),
                column![
                    text(u.name.as_str()).size(14).font(nexus_ui::bold()),
                    ui.muted(what).size(12).wrapping(text::Wrapping::None),
                ]
                .spacing(2)
                .width(Length::Fill)
                .clip(true),
                chip,
            ]
            .spacing(10)
            .align_y(Alignment::Center);
            let mut actions = row![].spacing(8);
            for action in &u.actions {
                let (label, kind) = match action {
                    Action::StopSharing { .. } => ("Stop sharing", Button::Solid),
                    Action::StopRecording => ("Stop recording", Button::Solid),
                    Action::StopCasting => ("Stop", Button::Solid),
                    Action::Mute { muted: false, .. } => ("Mute", Button::Plain),
                    Action::Mute { muted: true, .. } => ("Unmute", Button::Plain),
                    Action::Close { .. } => ("Close app", Button::Plain),
                    Action::Refuse { .. } => ("Don't allow again", Button::Plain),
                };
                actions = actions.push(button(label, kind, Msg::Do(action.clone())));
            }
            rows = rows.push(
                column![
                    head,
                    container(actions).padding(Padding {
                        left: 38.0,
                        ..Padding::ZERO
                    })
                ]
                .spacing(8),
            );
        }
        if self.uses.is_empty() {
            rows = rows.push(ui.muted("Nothing is in use."));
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
            .take(6)
            .collect();
        if !lately.is_empty() {
            let mut list = column![ui.muted("Used lately").size(12)].spacing(6);
            for p in lately {
                let ago = inuse::now().saturating_sub(p.ended) / 60;
                let ago = match ago {
                    0 => "just now".to_owned(),
                    1..60 => format!("{ago} min ago"),
                    _ => format!("{} h ago", ago / 60),
                };
                list = list.push(
                    row![
                        text(p.name.as_str()).size(13).width(Length::Fill),
                        ui.muted(format!("{}, {ago}", p.kind.word())).size(12),
                    ]
                    .spacing(8),
                );
            }
            rows = rows.push(ui.rule()).push(list);
        }
        let close = ui
            .icon_button(
                glyph::line(glyph::CLOSE, 14.0, ui.ink()),
                Some(Message::Marks(Msg::Close)),
                false,
                self.ring.is(at),
            )
            .width(28)
            .height(28);
        let head = row![
            text("In use")
                .size(16)
                .font(nexus_ui::bold())
                .width(Length::Fill),
            close
        ]
        .align_y(Alignment::Center);
        let ink = ui.ink();
        let panel = ui
            .panel(column![head, rows].spacing(14).padding(16), 16.0)
            .width(360);
        let panel = container(mouse_area(panel).on_press(Message::Ignore)).style(move |_| {
            container::Style {
                text_color: Some(ink),
                ..container::Style::default()
            }
        });
        mouse_area(
            container(panel)
                .align_right(Length::Fill)
                .height(Length::Fill)
                .padding(Padding {
                    top: TOP_BAR as f32 + 6.0,
                    right: 8.0,
                    ..Padding::ZERO
                }),
        )
        .on_press(Message::Marks(Msg::Close))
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
