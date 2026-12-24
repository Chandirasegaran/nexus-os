//! Keyboard shortcuts and focus navigation.

use crate::app::{Detail, Msg, MusicApp, Screen, Section, SidePanel};
use iced::Task;
use iced::keyboard::{Key, Modifiers, key::Named};
use iced::widget::{Id, operation};
use nexus_app::{Cx, KeyPress};

pub const SEARCH_ID: &str = "nexus-music-search";
pub const SHEET_INPUT_ID: &str = "nexus-music-sheet-input";

fn control_key(app: &mut MusicApp, c: &str, cx: &mut Cx<Msg>) -> Task<Msg> {
    match c {
        "f" => {
            app.screen = Screen::Library;
            operation::focus(Id::new(SEARCH_ID))
        }
        "1" => app.update(Msg::Screen(Screen::Library), cx),
        "2" => app.update(Msg::Screen(Screen::NowPlaying), cx),
        "m" => app.update(Msg::ToggleMini, cx),
        "n" => app.update(Msg::NewPlaylist(None), cx),
        "q" => app.update(Msg::Quit, cx),
        _ => Task::none(),
    }
}

fn named_key(app: &mut MusicApp, n: Named, press: &KeyPress, cx: &mut Cx<Msg>) -> Task<Msg> {
    match n {
        Named::ArrowRight if press.modifiers.control() => app.update(Msg::Next, cx),
        Named::ArrowLeft if press.modifiers.control() => app.update(Msg::Prev, cx),
        Named::ArrowRight if !press.captured => app.update(Msg::SeekBy(5000), cx),
        Named::ArrowLeft if !press.captured => app.update(Msg::SeekBy(-5000), cx),
        Named::Space if !press.captured => app.update(Msg::Toggle, cx),
        Named::ArrowDown if !press.captured => move_focus(app, 1),
        Named::ArrowUp if !press.captured => move_focus(app, -1),
        Named::Home if !press.captured => set_focus(app, 0),
        Named::End if !press.captured => set_focus(app, usize::MAX),
        Named::Enter if !press.captured => activate_focus(app, cx),
        Named::Escape => escape_action(app, cx),
        _ => Task::none(),
    }
}

fn char_key(app: &mut MusicApp, ch: &str, cx: &mut Cx<Msg>) -> Task<Msg> {
    match ch {
        "/" => {
            app.screen = Screen::Library;
            operation::focus(Id::new(SEARCH_ID))
        }
        "q" => app.update(Msg::ToggleSide(SidePanel::Queue), cx),
        "e" => app.update(Msg::ToggleSide(SidePanel::Sound), cx),
        "s" => app.update(Msg::ToggleShuffle, cx),
        "r" => app.update(Msg::CycleRepeat),
        "f" => app.update(Msg::ToggleFavouriteCurrent, cx),
        "n" => app.update(Msg::Next, cx),
        "p" => app.update(Msg::Prev, cx),
        _ => Task::none(),
    }
}

fn escape_action(app: &mut MusicApp, cx: &mut Cx<Msg>) -> Task<Msg> {
    if app.mini {
        return app.update(Msg::ToggleMini, cx);
    }
    if app.side.is_some() {
        app.side = None;
        return Task::none();
    }
    if !app.query.is_empty() {
        return app.update(Msg::Query(String::new()), cx);
    }
    if app.detail.is_some() {
        app.detail = None;
        app.recompute();
        return Task::none();
    }
    if app.screen == Screen::NowPlaying {
        return app.update(Msg::Screen(Screen::Library), cx);
    }
    app.list_focus = None;
    Task::none()
}

fn row_count(app: &MusicApp) -> usize {
    if app.screen != Screen::Library {
        return 0;
    }
    match (&app.section, &app.detail) {
        (Section::Albums, None) if app.query.is_empty() => app.lib.albums.len(),
        (Section::Artists, None) if app.query.is_empty() => app.lib.artists.len(),
        (Section::Genres, None) if app.query.is_empty() => app.lib.genres.len(),
        (Section::Folders, None) if app.query.is_empty() => app.lib.folders.len(),
        _ => app.shown_tracks.len(),
    }
}

fn move_focus(app: &mut MusicApp, delta: isize) -> Task<Msg> {
    let n = row_count(app);
    if n == 0 {
        app.list_focus = None;
        return Task::none();
    }
    let next = match app.list_focus {
        Some(i) => (i as isize + delta).clamp(0, n as isize - 1) as usize,
        None if delta > 0 => 0,
        None => n - 1,
    };
    app.list_focus = Some(next);
    scroll_focus(app, next)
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
    let row_h = crate::view::ROW_H;
    let y = at as f32 * row_h;
    let view = app.view_h.max(row_h);
    let to = app.scroll_y.clamp((y + row_h - view).max(0.0), y);
    if (to - app.scroll_y).abs() < 0.5 {
        return Task::none();
    }
    app.scroll_y = to;
    operation::scroll_to(
        Id::new(crate::view::library::LIST_ID),
        operation::AbsoluteOffset { x: 0.0, y: to },
    )
}

fn activate_focus(app: &mut MusicApp, cx: &mut Cx<Msg>) -> Task<Msg> {
    let Some(at) = app.list_focus else {
        return Task::none();
    };
    if app.query.is_empty() && app.detail.is_none() {
        match app.section {
            Section::Albums => {
                if let Some(g) = app.lib.albums.get(at) {
                    return app.update(Msg::OpenDetail(Detail::Album(g.key.clone())), cx);
                }
            }
            Section::Artists => {
                if let Some(g) = app.lib.artists.get(at) {
                    return app.update(Msg::OpenDetail(Detail::Artist(g.key.clone())), cx);
                }
            }
            Section::Genres => {
                if let Some(g) = app.lib.genres.get(at) {
                    return app.update(Msg::OpenDetail(Detail::Genre(g.key.clone())), cx);
                }
            }
            Section::Folders => {
                if let Some(g) = app.lib.folders.get(at) {
                    return app.update(Msg::OpenDetail(Detail::Folder(g.key.clone())), cx);
                }
            }
            _ => {}
        }
    }
    app.update(Msg::PlayRow(at), cx)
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
