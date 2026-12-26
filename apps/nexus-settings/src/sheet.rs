//! The one kind of window over a page: a question, sometimes with fields.

use crate::pages::{self, Fx, Msg, State, Then, accounts::FaceStep};
use iced::{
    Element, Length, Task,
    keyboard::{Key, key::Named},
    widget::{Space, canvas, column, operation, row, text},
};
use nexus_app::KeyPress;
use nexus_auth::face;
use nexus_ui::{Kind, Ui, bold};

/// The id of the first field, to put the keyboard in it.
pub const FIRST: &str = "settings-sheet-field";

/// What was typed, never printed: it may be a password.
#[derive(Clone)]
pub struct Hidden(pub String);

impl std::fmt::Debug for Hidden {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("\u{2026}")
    }
}

/// Write over a secret before its memory is let go.
pub fn wipe(secret: &mut String) {
    let mut bytes = std::mem::take(secret).into_bytes();
    bytes.fill(0);
    std::hint::black_box(&bytes);
}

#[derive(Debug, Clone)]
pub enum Act {
    Typed(usize, Hidden),
    Ok,
    Cancel,
    /// This camera for face unlock.
    Camera(usize),
    /// Keep the new screen layout, or go back.
    Keep(bool),
}

#[derive(Clone)]
pub struct Field {
    pub label: &'static str,
    pub value: String,
    pub secret: bool,
}

impl Drop for Field {
    fn drop(&mut self) {
        if self.secret {
            wipe(&mut self.value);
        }
    }
}

impl std::fmt::Debug for Field {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let value = if self.secret { "\u{2026}" } else { &self.value };
        write!(f, "{}: {value}", self.label)
    }
}

impl Field {
    pub fn new(label: &'static str, value: impl Into<String>) -> Self {
        Self {
            label,
            value: value.into(),
            secret: false,
        }
    }

    pub fn secret(label: &'static str) -> Self {
        Self {
            label,
            value: String::new(),
            secret: true,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Form {
    pub title: String,
    pub body: String,
    pub fields: Vec<Field>,
    pub ok: &'static str,
    pub then: Then,
    /// Why the last try did not work.
    pub error: String,
}

impl Form {
    pub fn new(
        title: impl Into<String>,
        body: impl Into<String>,
        ok: &'static str,
        then: Then,
    ) -> Self {
        Self {
            title: title.into(),
            body: body.into(),
            fields: Vec::new(),
            ok,
            then,
            error: String::new(),
        }
    }

    pub fn field(mut self, field: Field) -> Self {
        self.fields.push(field);
        self
    }
}

#[derive(Debug, Clone)]
pub enum Sheet {
    /// Seconds left before the screens go back.
    Keep(u64),
    Form(Form),
    /// Something to look at, such as a code to scan.
    Picture {
        title: String,
        body: String,
        picture: iced::widget::image::Handle,
    },
    /// A finger being saved: what the reader asks now.
    Finger(String),
    /// Setting up face unlock.
    Face(FaceStep),
    /// Waiting for new shortcut keys: what they are for.
    Record(String),
}

impl Sheet {
    pub fn key(&mut self, press: &KeyPress) -> Option<Msg> {
        match press.key {
            Key::Named(Named::Enter) if !press.captured => Some(Msg::Sheet(match self {
                // Blind Enter on a dark screen must not keep it.
                Self::Keep(_) => Act::Keep(false),
                Self::Form(_) => Act::Ok,
                Self::Picture { .. } | Self::Finger(_) | Self::Record(_) => Act::Cancel,
                Self::Face(FaceStep::Welcome | FaceStep::Choose { .. } | FaceStep::Done(_)) => Act::Ok,
                Self::Face(_) => Act::Cancel,
            })),
            Key::Named(Named::Tab) => Some(Msg::Task(press.modifiers.shift())),
            Key::Character(ref c) if matches!(self, Self::Keep(_)) && c.as_str() == "k" => {
                Some(Msg::Sheet(Act::Keep(true)))
            }
            _ => None,
        }
    }

    pub fn update(self, act: Act, state: &mut State, fx: &mut Fx) -> Option<Self> {
        match (self, act) {
            (Self::Keep(_), Act::Keep(keep)) => {
                pages::display::keep(state, keep, fx);
                None
            }
            (Self::Keep(_), Act::Cancel) => {
                pages::display::keep(state, false, fx);
                None
            }
            (Self::Form(mut form), Act::Typed(i, value)) => {
                if let Some(f) = form.fields.get_mut(i) {
                    if f.secret {
                        wipe(&mut f.value);
                    }
                    f.value = value.0;
                }
                Some(Self::Form(form))
            }
            (Self::Form(mut form), Act::Ok) => {
                let mut values: Vec<String> = form.fields.iter().map(|f| f.value.clone()).collect();
                let done = pages::submit(state, &form.then, &values, fx);
                for (field, value) in form.fields.iter().zip(&mut values) {
                    if field.secret {
                        wipe(value);
                    }
                }
                match done {
                    Ok(()) => None,
                    Err(why) => {
                        form.error = why;
                        Some(Self::Form(form))
                    }
                }
            }
            (Self::Form(form), Act::Cancel) => {
                pages::cancel(state, &form.then);
                None
            }
            (Self::Picture { .. }, Act::Cancel | Act::Ok) => None,
            (Self::Finger(_), Act::Cancel | Act::Ok) => {
                if let Some(stop) = state.finger.take() {
                    let _ = stop.try_send(());
                }
                None
            }
            (Self::Face(step), Act::Ok) => pages::accounts::face_ok(state, &step, fx),
            (Self::Face(_), Act::Camera(number)) => pages::accounts::face_camera(state, number),
            (Self::Face(_), Act::Cancel) => {
                // Shuts the connection: the camera stops and nothing is kept.
                state.face = None;
                None
            }
            (Self::Record(_), Act::Cancel | Act::Ok) => {
                pages::shortcuts::stop(state);
                None
            }
            (sheet, _) => Some(sheet),
        }
    }

    pub fn view<'a>(&'a self, ui: Ui) -> Element<'a, Msg> {
        let (title, body) = match self {
            Self::Keep(left) => (
                "Keep these screen settings?".to_owned(),
                format!("Going back to the old ones in {left} seconds. Press K to keep."),
            ),
            Self::Form(f) => (f.title.clone(), f.body.clone()),
            Self::Picture { title, body, .. } => (title.clone(), body.clone()),
            Self::Finger(words) => ("Add a fingerprint".to_owned(), words.clone()),
            Self::Face(step) => face_words(step),
            Self::Record(what) => (
                "Press the new keys".to_owned(),
                format!("{what} Esc cancels; waits 10 seconds."),
            ),
        };
        let mut content = column![text(title).size(18).font(bold()).color(ui.ink())].spacing(12);
        if !body.is_empty() {
            content = content.push(ui.muted(body).size(13));
        }
        let mut buttons = row![Space::new().width(Length::Fill)].spacing(8);
        match self {
            Self::Keep(_) => {
                buttons = buttons
                    .push(ui.button(
                        "Go back",
                        Kind::Solid,
                        Some(Msg::Sheet(Act::Keep(false))),
                        false,
                    ))
                    .push(ui.button(
                        "Keep",
                        Kind::Plain,
                        Some(Msg::Sheet(Act::Keep(true))),
                        false,
                    ));
            }
            Self::Form(f) => {
                for (i, field) in f.fields.iter().enumerate() {
                    let mut input = ui
                        .text_field(field.label, &field.value)
                        .secure(field.secret)
                        .on_input(move |v| Msg::Sheet(Act::Typed(i, Hidden(v))))
                        .on_submit(Msg::Sheet(Act::Ok));
                    if i == 0 {
                        input = input.id(FIRST);
                    }
                    content =
                        content.push(column![ui.muted(field.label).size(12), input].spacing(4));
                }
                if !f.error.is_empty() {
                    content = content.push(text(f.error.clone()).size(13).color(ui.states().low));
                }
                buttons = buttons
                    .push(ui.button("Cancel", Kind::Plain, Some(Msg::Sheet(Act::Cancel)), false))
                    .push(ui.button(f.ok, Kind::Solid, Some(Msg::Sheet(Act::Ok)), false));
            }
            Self::Picture { .. } => {}
            Self::Face(step) => {
                if let FaceStep::Looking { picture, percent, hint } = step {
                    content = content.push(looking(ui, picture.clone(), *percent));
                    content = content.push(
                        iced::widget::container(text(hint.text()).size(15).color(ui.ink()))
                            .center_x(Length::Fill),
                    );
                }
                if let FaceStep::Choose { cameras, chosen, picture, hint } = step {
                    content = content.push(cameras_list(ui, cameras, *chosen));
                    content = content.push(sees(picture.clone()));
                    let said = hint.map_or("Starting the camera\u{2026}", face::Hint::text);
                    content = content.push(
                        iced::widget::container(text(said).size(15).color(ui.ink()))
                            .center_x(Length::Fill),
                    );
                }
                if let FaceStep::Done(Some(said)) = step {
                    content = content.push(text(*said).size(13).color(ui.ink()));
                }
                let (left, main) = match step {
                    FaceStep::Welcome => ("Cancel", Some("Get started")),
                    FaceStep::Choose { .. } => ("Cancel", Some("Use this camera")),
                    FaceStep::Done(_) => ("Done", Some("Try it now")),
                    FaceStep::Failed(_) => ("Close", None),
                    _ => ("Cancel", None),
                };
                buttons = buttons.push(ui.button(left, Kind::Plain, Some(Msg::Sheet(Act::Cancel)), false));
                if let Some(main) = main {
                    buttons = buttons.push(ui.button(main, Kind::Solid, Some(Msg::Sheet(Act::Ok)), false));
                }
            }
            Self::Finger(_) | Self::Record(_) => {
                buttons = buttons.push(ui.button(
                    "Cancel",
                    Kind::Plain,
                    Some(Msg::Sheet(Act::Cancel)),
                    false,
                ));
            }
        }
        if let Self::Picture { picture, .. } = self {
            content = content.push(
                iced::widget::container(
                    iced::widget::image(picture.clone()).width(240).height(240),
                )
                .center_x(Length::Fill),
            );
            buttons =
                buttons.push(ui.button("Done", Kind::Solid, Some(Msg::Sheet(Act::Cancel)), false));
        }
        content = content.push(buttons);
        ui.panel(content.padding(20), 16.0).width(420).into()
    }

    pub fn debug(&self) -> serde_json::Value {
        match self {
            Self::Keep(left) => serde_json::json!({ "kind": "keep", "left": left }),
            Self::Picture { title, .. } => serde_json::json!({ "kind": "picture", "title": title }),
            Self::Finger(words) => serde_json::json!({ "kind": "finger", "words": words }),
            // Never the picture itself.
            Self::Face(step) => {
                let (title, body) = face_words(step);
                let mut said = serde_json::json!({ "kind": "face", "title": title, "words": body });
                if let FaceStep::Looking { picture, percent, hint } = step {
                    said["percent"] = (*percent).into();
                    said["hint"] = hint.text().into();
                    said["picture"] = picture.is_some().into();
                }
                if let FaceStep::Choose { cameras, chosen, picture, hint } = step {
                    said["cameras"] = cameras.iter().map(|c| c.name.clone()).collect::<Vec<_>>().into();
                    said["chosen"] = (*chosen).into();
                    said["hint"] = hint.map(face::Hint::text).into();
                    said["picture"] = picture.is_some().into();
                }
                if let FaceStep::Done(tried) = step {
                    said["tried"] = (*tried).into();
                }
                said
            }
            Self::Record(what) => serde_json::json!({ "kind": "record", "words": what }),
            Self::Form(f) => serde_json::json!({
                "kind": "form",
                "title": f.title,
                "error": f.error,
                "fields": f.fields.iter().map(|f| {
                    if !f.secret { f.value.clone() }
                    else if f.value.is_empty() { String::new() }
                    else { "*".into() }
                }).collect::<Vec<_>>(),
            }),
        }
    }
}

fn face_words(step: &FaceStep) -> (String, String) {
    let (title, body) = match step {
        FaceStep::Password => ("Face unlock", "Give your password in the password window."),
        FaceStep::Welcome => (
            "Set up face unlock",
            "The infrared camera learns your face, so that you can unlock by looking at the screen. \
             Pictures are never saved, and everything stays on this computer. It takes about ten seconds.",
        ),
        FaceStep::Choose { .. } => ("Choose a camera", "Look at it and see whether it finds you."),
        FaceStep::Looking { .. } => ("Learning your face", ""),
        FaceStep::Done(_) => ("All set", "Your password and PIN keep working."),
        FaceStep::Failed(why) => ("Face unlock was not set up", *why),
    };
    (title.to_owned(), body.to_owned())
}

/// Diameter of the live picture, and the room for the ring around it.
const LIVE: f32 = 240.0;
const RING: f32 = 268.0;

/// The ring around the picture, filled as far as it has learned.
struct Ring {
    percent: u8,
    track: iced::Color,
    fill: iced::Color,
}

impl<M> canvas::Program<M> for Ring {
    type State = ();

    fn draw(
        &self,
        _: &(),
        renderer: &iced::Renderer,
        _: &iced::Theme,
        bounds: iced::Rectangle,
        _: iced::mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        // So that the whole field is repainted, width of the line included.
        frame.fill_rectangle(iced::Point::ORIGIN, frame.size(), iced::Color::TRANSPARENT);
        let centre = frame.center();
        let radius = RING / 2.0 - 5.0;
        let stroke = |color| {
            canvas::Stroke::default()
                .with_width(6.0)
                .with_color(color)
                .with_line_cap(canvas::LineCap::Round)
        };
        frame.stroke(&canvas::Path::circle(centre, radius), stroke(self.track));
        if self.percent > 0 {
            let top = -std::f32::consts::FRAC_PI_2;
            let ring = canvas::Path::new(|p| {
                p.arc(canvas::path::Arc {
                    center: centre,
                    radius,
                    start_angle: iced::Radians(top),
                    end_angle: iced::Radians(top + std::f32::consts::TAU * f32::from(self.percent) / 100.0),
                });
            });
            frame.stroke(&ring, stroke(self.fill));
        }
        vec![frame.into_geometry()]
    }
}

/// The cameras to choose from. An ordinary one is there, with why it cannot be
/// used, so that nobody looks for it in vain.
fn cameras_list<'a>(ui: Ui, cameras: &[face::Lens], chosen: Option<usize>) -> Element<'a, Msg> {
    let rows = cameras.iter().map(|c| {
        let on = chosen == Some(c.number);
        let kind = if c.infrared {
            "Infrared camera"
        } else {
            "Ordinary camera: a photo could fool it"
        };
        let ink = match (on, c.infrared) {
            (true, _) => ui.on_accent(),
            (_, true) => ui.ink(),
            _ => ui.mute(),
        };
        let small = if on { ui.on_accent() } else { ui.mute() };
        let words = column![
            text(c.name.clone()).size(14).color(ink),
            text(kind).size(12).color(small),
        ]
        .spacing(2)
        .width(Length::Fill);
        let press = c.infrared.then_some(Msg::Sheet(Act::Camera(c.number)));
        ui.row_button(words, press, on, false).width(Length::Fill).height(52).into()
    });
    iced::widget::Column::with_children(rows).spacing(6).into()
}

/// What a camera sees while it is tried; its room is kept until it does.
fn sees<'a>(picture: Option<iced::widget::image::Handle>) -> Element<'a, Msg> {
    const SIDE: f32 = 180.0;
    let inside: Element<'a, Msg> = match picture {
        Some(picture) => iced::widget::image(picture).width(SIDE).height(SIDE).into(),
        None => Space::new().width(SIDE).height(SIDE).into(),
    };
    iced::widget::container(inside).center_x(Length::Fill).into()
}

fn looking<'a>(ui: Ui, picture: Option<iced::widget::image::Handle>, percent: u8) -> Element<'a, Msg> {
    let ring = canvas::Canvas::new(Ring { percent, track: ui.mute().scale_alpha(0.3), fill: ui.accent() })
        .width(RING)
        .height(RING);
    let mut layers = iced::widget::stack![ring];
    if let Some(picture) = picture {
        layers = layers.push(
            iced::widget::container(iced::widget::image(picture).width(LIVE).height(LIVE))
                .center_x(RING)
                .center_y(RING),
        );
    }
    iced::widget::container(layers).center_x(Length::Fill).into()
}

/// Tab inside a sheet.
pub fn tab(back: bool) -> Task<Msg> {
    if back {
        operation::focus_previous()
    } else {
        operation::focus_next()
    }
}
