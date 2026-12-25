//! The page over an app that has reached its limit for today. The window
//! manager says which window; here it is drawn over it, never while the
//! screen is guarded and never while the camera or microphone is in use.

use crate::{
    app::{Data, Message},
    link,
    surfaces,
};
use iced::{
    Alignment, Element, Length, Task as Do,
    keyboard::{Key, key::Named},
    widget::{column, container, row, text},
    window,
};
use iced_layershell::reexport::Layer;
use nexus_ipc::{OutputInfo, Rect, Request, WindowInfo};
use nexus_ui::{Kind, bold};

const BUTTONS: [&str; 3] = ["5 more minutes", "Not today", "Close"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Msg {
    /// One of `BUTTONS`.
    Choose(usize),
}

/// Where the page goes.
#[derive(Debug, Clone, PartialEq)]
pub struct Place {
    pub window: u64,
    pub output: String,
    /// The window's part of that screen, from the screen's top left.
    pub rect: Rect,
    /// Over a full-screen window, which lies above the usual layer.
    pub full: bool,
}

#[derive(Debug)]
struct Page {
    id: window::Id,
    place: Place,
    /// The button the keyboard is on. None at first: the page may come while
    /// somebody types.
    on: Option<usize>,
}

#[derive(Debug, Default)]
pub struct Limit {
    /// What the window manager says is due: the window and its app.
    pub due: Option<(u64, String)>,
    page: Option<Page>,
}

/// For the tests, which cannot tell the page from the app by name.
fn said(what: &str) {
    if std::env::var_os("NEXUS_DEBUG_LIMIT").is_some() {
        eprintln!("nexus-shell: limit page {what}");
    }
}

/// The place for the page of `due`, or none when it must not be shown.
pub fn place(
    due: Option<u64>,
    windows: &[WindowInfo],
    outputs: &[OutputInfo],
    guarded: bool,
    in_call: bool,
) -> Option<Place> {
    if guarded || in_call {
        return None;
    }
    let w = windows
        .iter()
        .find(|w| Some(w.id) == due && w.focused && !w.minimized)?;
    let o = outputs.iter().find(|o| o.name == w.output)?;
    let (left, top) = (w.rect.x.max(o.rect.x), w.rect.y.max(o.rect.y));
    let right = (w.rect.x + w.rect.w).min(o.rect.x + o.rect.w);
    let bottom = (w.rect.y + w.rect.h).min(o.rect.y + o.rect.h);
    (right > left && bottom > top).then(|| Place {
        window: w.id,
        output: o.name.clone(),
        rect: Rect {
            x: left - o.rect.x,
            y: top - o.rect.y,
            w: right - left,
            h: bottom - top,
        },
        full: w.state == "fullscreen",
    })
}

impl Limit {
    pub fn owns(&self, window: window::Id) -> bool {
        self.page.as_ref().is_some_and(|p| p.id == window)
    }

    /// Open, move or close the surface to match `want`.
    pub fn sync(&mut self, want: Option<Place>) -> Do<Message> {
        match (&mut self.page, want) {
            (None, None) => Do::none(),
            (Some(page), None) => {
                let id = page.id;
                self.page = None;
                said("down");
                crate::app::close_surface(id)
            }
            (Some(page), Some(want))
                if page.place.window == want.window
                    && page.place.output == want.output
                    && page.place.full == want.full =>
            {
                if page.place.rect == want.rect {
                    return Do::none();
                }
                let (id, r) = (page.id, want.rect);
                page.place = want;
                Do::batch([
                    Do::done(Message::SizeChange {
                        id,
                        size: (r.w as u32, r.h as u32),
                    }),
                    Do::done(Message::MarginChange {
                        id,
                        margin: (r.y, 0, 0, r.x),
                    }),
                ])
            }
            (_, Some(want)) => {
                let close = self.sync(None);
                let r = want.rect;
                let layer = if want.full {
                    Layer::Overlay
                } else {
                    Layer::Top
                };
                let settings =
                    surfaces::limit(&want.output, (r.w as u32, r.h as u32), (r.x, r.y), layer);
                let (id, open) = crate::app::open_surface(settings);
                self.page = Some(Page {
                    id,
                    place: want,
                    on: None,
                });
                said("up");
                Do::batch([close, open])
            }
        }
    }

    pub fn choose(&mut self, Msg::Choose(i): Msg) {
        let (Some((window, app)), true) = (self.due.clone(), self.page.is_some()) else {
            return;
        };
        let request = match i {
            0 => Request::LimitMore { app },
            1 => Request::LimitOff { app },
            _ => Request::LimitClose { id: window },
        };
        link::send(&request);
    }

    /// Tab and the arrows move between the buttons; Enter presses the one
    /// they are on.
    pub fn key(&mut self, key: &Key, shift: bool) {
        let Some(page) = &mut self.page else { return };
        let step = match key {
            Key::Named(Named::Tab) if shift => 2,
            Key::Named(Named::Tab | Named::ArrowRight | Named::ArrowDown) => 1,
            Key::Named(Named::ArrowLeft | Named::ArrowUp) => 2,
            Key::Named(Named::Enter | Named::Space) => {
                if let Some(i) = page.on {
                    self.choose(Msg::Choose(i));
                }
                return;
            }
            _ => return,
        };
        page.on = Some(match page.on {
            None if step == 1 => 0,
            None => BUTTONS.len() - 1,
            Some(i) => (i + step) % BUTTONS.len(),
        });
    }

    pub fn view<'a>(&'a self, data: &'a Data) -> Element<'a, Message> {
        let ui = data.ui;
        let Some(page) = &self.page else {
            return iced::widget::Space::new().into();
        };
        let name = data
            .windows
            .iter()
            .find(|w| w.id == page.place.window)
            .map(|w| {
                data.apps
                    .of_window(&w.app_id)
                    .map_or_else(|| w.app_id.clone(), |a| a.entry.name.clone())
            })
            .unwrap_or_default();
        let button = |i: usize| {
            ui.button(
                BUTTONS[i],
                Kind::Raised,
                Some(Message::Limit(Msg::Choose(i))),
                page.on == Some(i),
            )
        };
        let buttons: Element<'a, Message> = if page.place.rect.w < 460 {
            column![button(0), button(1), button(2)]
                .spacing(8)
                .align_x(Alignment::Center)
                .into()
        } else {
            row![button(0), button(1), button(2)].spacing(8).into()
        };
        let words = |t: String, size: u32| {
            text(t)
                .size(size)
                .color(ui.ink())
                .align_x(Alignment::Center)
        };
        let inside = column![
            words(format!("Time is up for {name} today"), 22).font(bold()),
            words("Nothing is closed, and your work is where you left it.".into(), 14),
            buttons,
            text("\u{201c}Not today\u{201d} turns this limit off until tomorrow.")
                .size(12)
                .color(ui.mute())
                .align_x(Alignment::Center),
        ]
        .spacing(16)
        .align_x(Alignment::Center);
        let fill = ui.panel_fill();
        container(inside)
            .center_x(Length::Fill)
            .center_y(Length::Fill)
            .padding(16)
            .style(move |_| container::Style {
                // Solid: what is behind must not be read through it.
                background: Some(iced::Color { a: 1.0, ..fill }.into()),
                ..container::Style::default()
            })
            .into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn never_over_a_call_or_a_guarded_screen() {
        let window = WindowInfo {
            id: 1,
            title: String::new(),
            app_id: "a".into(),
            output: "one".into(),
            workspace: 0,
            rect: Rect {
                x: 1900,
                y: -10,
                w: 800,
                h: 600,
            },
            state: "floating".into(),
            focused: true,
            minimized: false,
            above: false,
            x11: false,
            decorated: true,
            pid: 0,
        };
        let output = OutputInfo {
            name: "one".into(),
            rect: Rect {
                x: 1920,
                y: 0,
                w: 1280,
                h: 720,
            },
            ..OutputInfo::default()
        };
        let at = |guarded, call, w: &WindowInfo| {
            place(
                Some(1),
                std::slice::from_ref(w),
                std::slice::from_ref(&output),
                guarded,
                call,
            )
        };
        // Only what of the window is on its screen.
        let got = at(false, false, &window).unwrap();
        assert_eq!(
            got.rect,
            Rect {
                x: 0,
                y: 0,
                w: 780,
                h: 590
            }
        );
        assert_eq!(at(true, false, &window), None);
        assert_eq!(at(false, true, &window), None);
        let mut other = window.clone();
        other.focused = false;
        assert_eq!(at(false, false, &other), None);
    }
}
