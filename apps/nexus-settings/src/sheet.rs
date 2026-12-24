//! The one kind of window over a page: a question, sometimes with fields.

use crate::pages::{self, Fx, Msg, State, Then};
use iced::{
    Element, Length, Task,
    keyboard::{Key, key::Named},
    widget::{Space, column, operation, row, text},
};
use nexus_app::KeyPress;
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

/// Tab inside a sheet.
pub fn tab(back: bool) -> Task<Msg> {
    if back {
        operation::focus_previous()
    } else {
        operation::focus_next()
    }
}
