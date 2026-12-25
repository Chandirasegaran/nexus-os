//! The keyboard, with the keys people know from the Windows file manager.

use crate::actions::Sheet;
use crate::app::{Files, Msg};
use crate::geometry::Mode;
use crate::tab::Place;
use iced::Task;
use iced::keyboard::{Key, key::Named};
use iced::widget::operation;
use nexus_app::{Cx, KeyPress};

impl Files {
    /// Keys while a sheet is up: move among its buttons, press one.
    fn sheet_key(&mut self, press: &KeyPress, cx: &mut Cx<Msg>) -> Task<Msg> {
        let named = match press.key {
            Key::Named(n) => Some(n),
            _ => None,
        };
        let forward = match named {
            Some(Named::Tab) => Some(!press.modifiers.shift()),
            Some(Named::ArrowRight | Named::ArrowDown) => Some(true),
            Some(Named::ArrowLeft | Named::ArrowUp) => Some(false),
            _ => None,
        };
        let enter = named == Some(Named::Enter) || (named == Some(Named::Space) && !press.captured);
        let move_in = |focus: &mut usize, len: usize, forward: bool| {
            *focus = (*focus + if forward { 1 } else { len.max(1) - 1 }) % len.max(1);
        };
        match self.sheets.first_mut() {
            Some(Sheet::Buttons { buttons, focus, .. }) => {
                if let Some(f) = forward {
                    move_in(focus, buttons.len(), f);
                } else if enter && let Some(b) = buttons.get(*focus) {
                    let msg = b.1.clone();
                    return self.handle(msg, cx);
                }
            }
            Some(Sheet::Clash {
                job,
                can_replace,
                focus,
                ..
            }) => {
                let job = *job;
                if let Some(f) = forward {
                    move_in(focus, if *can_replace { 3 } else { 2 }, f);
                } else if enter {
                    let choice = *focus as u8;
                    self.clash_answer(job, choice);
                } else if matches!(&press.key, Key::Character(c) if c.as_str() == "a") {
                    self.sheet_toggle();
                }
            }
            Some(Sheet::Input { .. } | Sheet::Rename { .. }) => {
                if named == Some(Named::Enter) {
                    return self.sheet_ok(cx);
                }
                if named == Some(Named::Tab) {
                    return if press.modifiers.shift() {
                        operation::focus_previous()
                    } else {
                        operation::focus_next()
                    };
                }
            }
            Some(Sheet::OpenWith { programs, pick, .. }) => {
                if let Some(f) = forward {
                    move_in(pick, programs.len(), f);
                } else if named == Some(Named::Enter) {
                    return self.sheet_ok(cx);
                } else if matches!(&press.key, Key::Character(c) if c.as_str() == "a") {
                    self.sheet_toggle();
                }
            }
            Some(Sheet::Preview(_)) => {
                if named == Some(Named::Space) || named == Some(Named::Enter) {
                    self.sheets.remove(0);
                } else if let Some(f) = forward {
                    // The arrows look at the next one.
                    self.sheets.remove(0);
                    let t = self.tab();
                    if let Some(i) = t.focus {
                        let n = if f {
                            (i + 1).min(t.len().saturating_sub(1))
                        } else {
                            i.saturating_sub(1)
                        };
                        self.tab_mut().select_only(n);
                        self.show_item(n);
                        return self.preview(cx);
                    }
                }
            }
            Some(Sheet::Properties(_)) => {
                // In the name field Enter renames; the field says so itself.
                if named == Some(Named::Enter) && !press.captured {
                    return self.handle(Msg::Prop(crate::properties::PropMsg::Done), cx);
                }
            }
            Some(Sheet::StillWorking) if named == Some(Named::Enter) => {
                return self.sheet_close(cx);
            }
            _ => {}
        }
        Task::none()
    }

    #[allow(clippy::too_many_lines)]
    pub fn typed(&mut self, press: &KeyPress, cx: &mut Cx<Msg>) -> Task<Msg> {
        if !self.sheets.is_empty() {
            return self.sheet_key(press, cx);
        }
        let named = match press.key {
            Key::Named(n) => Some(n),
            _ => None,
        };
        let ctrl = press.modifiers.control();
        let shift = press.modifiers.shift();
        let alt = press.modifiers.alt();
        // Keys in a text field belong to it, but a few end it.
        if self.renaming.is_some() {
            return match named {
                Some(Named::Enter) => self.rename_done(cx),
                Some(Named::Escape) => {
                    self.renaming = None;
                    Task::none()
                }
                _ => Task::none(),
            };
        }
        if self.path_text.is_some() {
            return match named {
                Some(Named::Enter) => self.path_go(cx),
                Some(Named::Escape) => {
                    self.path_text = None;
                    Task::none()
                }
                Some(Named::Tab) => self.path_complete(),
                _ => Task::none(),
            };
        }
        if press.captured {
            // The search field.
            return match named {
                Some(Named::Escape) => self.search(String::new(), false, cx),
                Some(Named::Enter) => {
                    if self.tab().len() > 0 {
                        self.tab_mut().select_only(0);
                    }
                    operation::focus("")
                }
                _ => Task::none(),
            };
        }
        let c = match &press.key {
            Key::Character(c) => c.to_lowercase(),
            _ => String::new(),
        };
        if alt {
            return match named {
                Some(Named::ArrowLeft) => self.handle(Msg::Back, cx),
                Some(Named::ArrowRight) => self.handle(Msg::Forward, cx),
                Some(Named::ArrowUp) => self.handle(Msg::Up, cx),
                Some(Named::Enter) => self.handle(Msg::Properties, cx),
                Some(Named::Home) => {
                    let home = self.env.home.clone();
                    self.go(Place::Folder(home), cx)
                }
                _ if c == "d" => self.handle(Msg::EditPath, cx),
                _ => Task::none(),
            };
        }
        if ctrl {
            let n = self.tabs.len();
            let msg = match c.as_str() {
                "a" if shift => Some(Msg::Invert),
                "a" => Some(Msg::SelectAll),
                "c" if shift => Some(Msg::CopyPath),
                "c" => Some(Msg::Copy),
                "x" => Some(Msg::Cut),
                "v" => Some(Msg::Paste),
                "z" if shift => Some(Msg::Redo),
                "z" => Some(Msg::Undo),
                "y" => Some(Msg::Redo),
                "t" if shift => Some(Msg::ReopenTab),
                "t" => Some(Msg::NewTab(None)),
                "w" => Some(Msg::CloseTab(self.active)),
                "h" => Some(Msg::ToggleHidden),
                "l" => Some(Msg::EditPath),
                "d" => Some(Msg::Delete),
                "r" => Some(Msg::Reload),
                "f" => return operation::focus(crate::app::SEARCH_ID),
                "n" if shift => Some(Msg::NewFolder),
                "=" | "+" => Some(Msg::Zoom(self.prefs.zoom + 0.15)),
                "-" => Some(Msg::Zoom(self.prefs.zoom - 0.15)),
                "0" => Some(Msg::Zoom(1.0)),
                "1" | "2" | "3" | "4" | "5" | "6" => {
                    let i = c.parse::<usize>().unwrap_or(1) - 1;
                    Some(Msg::SetMode(Mode::ALL[i]))
                }
                _ => match named {
                    Some(Named::Tab) => Some(Msg::SelectTab(
                        (self.active + if shift { n - 1 } else { 1 }) % n,
                    )),
                    Some(Named::PageDown) if shift => {
                        Some(Msg::TabEnter((self.active + 1).min(n - 1)))
                    }
                    Some(Named::PageUp) if shift => {
                        Some(Msg::TabEnter(self.active.saturating_sub(1)))
                    }
                    Some(Named::Enter) => Some(Msg::OpenNewTab),
                    _ => None,
                },
            };
            if let Some(msg) = msg {
                if let Msg::TabEnter(_) = msg {
                    self.tab_drag = Some(self.active);
                    let task = self.handle(msg, cx);
                    self.tab_drag = None;
                    return task;
                }
                return self.handle(msg, cx);
            }
        }
        match named {
            Some(Named::Enter) => self.handle(Msg::Open, cx),
            Some(Named::Delete) if shift => self.handle(Msg::DeleteForGood, cx),
            Some(Named::Delete) => self.handle(Msg::Delete, cx),
            Some(Named::F2) => self.handle(Msg::Rename, cx),
            Some(Named::F3) => operation::focus(crate::app::SEARCH_ID),
            Some(Named::F4) => self.handle(Msg::EditPath, cx),
            Some(Named::F5) => self.handle(Msg::Reload, cx),
            Some(Named::Backspace) => self.handle(Msg::Back, cx),
            Some(Named::ContextMenu) => {
                self.key_menu(cx);
                Task::none()
            }
            Some(Named::F10) if shift => {
                self.key_menu(cx);
                Task::none()
            }
            Some(Named::Escape) => {
                if matches!(self.tab().place, Place::Search { .. }) {
                    return self.search(String::new(), false, cx);
                }
                crate::app::shared().cut.clear();
                self.tab_mut().clear();
                Task::none()
            }
            Some(Named::Space) if ctrl => {
                let t = self.tab_mut();
                if let Some(i) = t.focus {
                    t.choose(i, true, false);
                }
                Task::none()
            }
            Some(Named::Space) => self.handle(Msg::Preview, cx),
            Some(
                n @ (Named::ArrowUp
                | Named::ArrowDown
                | Named::ArrowLeft
                | Named::ArrowRight
                | Named::Home
                | Named::End
                | Named::PageUp
                | Named::PageDown),
            ) => {
                self.arrow(n, ctrl, shift);
                Task::none()
            }
            _ => {
                if ctrl || alt || press.modifiers.logo() {
                    return Task::none();
                }
                let Some(text) = &press.text else {
                    return Task::none();
                };
                if text.is_empty() || text.chars().any(char::is_control) {
                    return Task::none();
                }
                if let Some(i) = self.tab_mut().jump(text) {
                    self.show_item(i);
                    return Task::none();
                }
                // Nothing here begins like that: look for it below.
                let typed = std::mem::take(&mut self.tab_mut().typed.0);
                let contents = self.search_contents;
                Task::batch([
                    self.search(typed, contents, cx),
                    operation::focus(crate::app::SEARCH_ID),
                    operation::move_cursor_to_end(crate::app::SEARCH_ID),
                ])
            }
        }
    }

    fn key_menu(&mut self, cx: &mut Cx<Msg>) {
        let on_item = !self.tab().selected.is_empty();
        self.context_menu(on_item, cx);
    }

    fn arrow(&mut self, key: Named, ctrl: bool, shift: bool) {
        let geo = self.geometry();
        if geo.count == 0 {
            return;
        }
        let rows = (self.view_height() / geo.cell.height).floor().max(1.0) as isize;
        let t = self.tab();
        let last = geo.count - 1;
        let to = match (t.focus, key) {
            (_, Named::Home) => 0,
            (_, Named::End) => last,
            (None, _) => 0,
            (Some(i), Named::ArrowLeft) => geo.step(i, -1, 0),
            (Some(i), Named::ArrowRight) => geo.step(i, 1, 0),
            (Some(i), Named::ArrowUp) => geo.step(i, 0, -1),
            (Some(i), Named::ArrowDown) => geo.step(i, 0, 1),
            (Some(i), Named::PageUp) => geo.step(i, 0, -rows),
            (Some(i), _) => geo.step(i, 0, rows),
        };
        let t = self.tab_mut();
        if ctrl && !shift {
            t.focus = Some(to);
        } else {
            t.choose(to, ctrl, shift);
        }
        self.show_item(to);
    }

    /// Tab in the path field: as far as the names agree.
    fn path_complete(&mut self) -> Task<Msg> {
        let Some(text) = &self.path_text else {
            return Task::none();
        };
        let Some(cut) = text.rfind('/') else {
            return Task::none();
        };
        let (dir, start) = text.split_at(cut + 1);
        let found: Vec<String> = std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.path().is_dir())
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|n| n.starts_with(start))
            .collect();
        let Some(first) = found.first() else {
            return Task::none();
        };
        let mut common = first.as_str();
        for f in &found {
            let n = common
                .char_indices()
                .zip(f.chars())
                .take_while(|((_, a), b)| a == b)
                .last()
                .map_or(0, |((i, a), _)| i + a.len_utf8());
            common = &common[..n];
        }
        let mut done = format!("{dir}{common}");
        if found.len() == 1 {
            done.push('/');
        }
        self.path_text = Some(done);
        operation::move_cursor_to_end(crate::app::PATH_ID)
    }
}
