//! Keyboard shortcuts and moving through a list with the keys.

use crate::app::{Msg, MusicApp, Screen, SidePanel};
use crate::view;
use iced::Task;
use iced::keyboard::{Key, Modifiers, key::Named};
use iced::widget::{Id, operation};
use nexus_app::{App, Cx, KeyPress};

pub const SEARCH_ID: &str = "nexus-music-search";
pub const SHEET_INPUT_ID: &str = "nexus-music-sheet-input";

fn search(app: &mut MusicApp) -> Task<Msg> {
    app.screen = Screen::Library;
    operation::focus(Id::new(SEARCH_ID))
}

fn control_key(app: &mut MusicApp, c: &str, cx: &mut Cx<Msg>) -> Task<Msg> {
    match c {
        "f" => search(app),
        "1" => app.update(Msg::Screen(Screen::Library), cx),
        "2" => app.update(Msg::Screen(Screen::NowPlaying), cx),
        "m" => app.update(Msg::ToggleMini, cx),
        "n" => app.update(Msg::NewPlaylist(None), cx),
        "q" => app.update(Msg::Quit, cx),
        _ => Task::none(),
    }
}

/// Left and right move through a grid that has the focus, else they seek.
fn sideways(app: &mut MusicApp, step: isize, cx: &mut Cx<Msg>) -> Task<Msg> {
    if app.list_focus.is_some() && columns(app) > 1 {
        move_focus(app, step)
    } else {
        app.update(Msg::SeekBy(5000 * step as i32), cx)
    }
}

fn named_key(app: &mut MusicApp, n: Named, press: &KeyPress, cx: &mut Cx<Msg>) -> Task<Msg> {
    let row = columns(app) as isize;
    match n {
        Named::ArrowRight if press.modifiers.control() => app.update(Msg::Next, cx),
        Named::ArrowLeft if press.modifiers.control() => app.update(Msg::Prev, cx),
        Named::Escape => escape_action(app, cx),
        _ if press.captured => Task::none(),
        Named::ArrowRight => sideways(app, 1, cx),
        Named::ArrowLeft => sideways(app, -1, cx),
        Named::Space => app.update(Msg::Toggle, cx),
        Named::ArrowDown => move_focus(app, row),
        Named::ArrowUp => move_focus(app, -row),
        Named::Home => set_focus(app, 0),
        Named::End => set_focus(app, usize::MAX),
        Named::Enter => activate_focus(app, cx),
        _ => Task::none(),
    }
}

fn char_key(app: &mut MusicApp, ch: &str, cx: &mut Cx<Msg>) -> Task<Msg> {
    let msg = match ch {
        "/" => return search(app),
        "q" => Msg::ToggleSide(SidePanel::Queue),
        "e" => Msg::ToggleSide(SidePanel::Sound),
        "s" => Msg::ToggleShuffle,
        "r" => Msg::CycleRepeat,
        "f" => Msg::ToggleFavouriteCurrent,
        "n" => Msg::Next,
        "p" => Msg::Prev,
        _ => return Task::none(),
    };
    app.update(msg, cx)
}

fn escape_action(app: &mut MusicApp, cx: &mut Cx<Msg>) -> Task<Msg> {
    if app.mini {
        app.update(Msg::ToggleMini, cx)
    } else if app.side.is_some() {
        app.side = None;
        Task::none()
    } else if !app.query.is_empty() {
        app.update(Msg::Query(String::new()), cx)
    } else if app.screen == Screen::NowPlaying {
        app.update(Msg::Screen(Screen::Library), cx)
    } else if app.detail.is_some() {
        app.update(Msg::BackDetail, cx)
    } else {
        app.list_focus = None;
        Task::none()
    }
}

fn row_count(app: &MusicApp) -> usize {
    if app.screen != Screen::Library {
        return 0;
    }
    app.groups().map_or(app.shown_tracks.len(), <[_]>::len)
}

/// Cells in one row of what is shown.
fn columns(app: &MusicApp) -> usize {
    if view::grid::is_grid(app) {
        view::grid::columns(app.view_w)
    } else {
        1
    }
}

fn move_focus(app: &mut MusicApp, delta: isize) -> Task<Msg> {
    let next = match app.list_focus {
        Some(i) => (i as isize + delta).max(0) as usize,
        None => 0,
    };
    set_focus(app, next)
}

fn set_focus(app: &mut MusicApp, at: usize) -> Task<Msg> {
    let n = row_count(app);
    if n == 0 {
        app.list_focus = None;
        return Task::none();
    }
    let next = at.min(n - 1);
    app.list_focus = Some(next);
    scroll_focus(app, next)
}

fn scroll_focus(app: &mut MusicApp, at: usize) -> Task<Msg> {
    let row_h = if view::grid::is_grid(app) {
        view::grid::ROW_H
    } else {
        view::ROW_H
    };
    let y = (at / columns(app)) as f32 * row_h;
    let view = app.view_h.max(row_h);
    let to = app.scroll_y.clamp((y + row_h - view).max(0.0), y);
    if (to - app.scroll_y).abs() < 0.5 {
        return Task::none();
    }
    app.scroll_y = to;
    app.request_visible_covers();
    operation::scroll_to(
        Id::new(view::library::LIST_ID),
        operation::AbsoluteOffset { x: 0.0, y: to },
    )
}

fn activate_focus(app: &mut MusicApp, cx: &mut Cx<Msg>) -> Task<Msg> {
    let Some(at) = app.list_focus else {
        return Task::none();
    };
    let msg = match app.groups() {
        Some(groups) => match groups.get(at) {
            Some(g) => Msg::OpenDetail(app.detail_of(g.key.clone())),
            None => return Task::none(),
        },
        None => Msg::PlayRow(at),
    };
    app.update(msg, cx)
}

impl MusicApp {
    pub fn handle_key(&mut self, press: KeyPress, cx: &mut Cx<Msg>) -> Task<Msg> {
        if self.sheet.is_some() {
            return Task::none();
        }
        if press.modifiers == Modifiers::CTRL
            && let Key::Character(c) = &press.key
        {
            return control_key(self, c.as_str(), cx);
        }
        if press.modifiers.alt() || press.modifiers.logo() {
            return Task::none();
        }
        if let Key::Named(n) = press.key {
            return named_key(self, n, &press, cx);
        }
        if !press.captured
            && let Some(t) = press.text.as_deref()
        {
            return char_key(self, t, cx);
        }
        Task::none()
    }
}
