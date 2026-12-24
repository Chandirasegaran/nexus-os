//! Keyboard navigation and shortcuts for `nexus-portal-files`.

use crate::app::{Msg, PickerApp, SEARCH_ID};
use crate::fileview::{self, ViewEvent};
use iced::Task;
use iced::keyboard::{Key, key::Named};
use iced::widget::operation;
use nexus_app::{App, Cx, KeyPress};

impl PickerApp {
    pub fn handle_key(&mut self, press: KeyPress, cx: &mut Cx<Msg>) -> Task<Msg> {
        let named = match press.key {
            Key::Named(n) => Some(n),
            _ => None,
        };
        let ctrl = press.modifiers.control();
        let shift = press.modifiers.shift();
        let alt = press.modifiers.alt();
        let ch = match &press.key {
            Key::Character(s) => s.to_lowercase(),
            _ => String::new(),
        };
        if ctrl {
            return self.handle_ctrl_key(&ch, press.captured, cx);
        }
        if alt {
            return self.handle_alt_key(named, &ch, cx);
        }
        if self.new_folder.is_some() {
            return if named == Some(Named::Escape) {
                self.update(Msg::CancelModal, cx)
            } else {
                Task::none()
            };
        }
        if press.captured {
            return self.handle_captured_key(named, shift, cx);
        }
        self.handle_list_key(named, press.text.as_deref(), ctrl, shift, cx)
    }

    fn handle_ctrl_key(&mut self, ch: &str, captured: bool, cx: &mut Cx<Msg>) -> Task<Msg> {
        match ch {
            "h" => self.update(Msg::ToggleHidden, cx),
            "l" => self.update(Msg::EditPath, cx),
            "f" => {
                self.list_focused = false;
                operation::focus(SEARCH_ID)
            }
            "n" => self.update(Msg::OpenNewFolder, cx),
            "a" if !captured => {
                self.model.select_all(self.is_multiple(), self.is_dir_mode());
                Task::none()
            }
            "r" => self.update(Msg::Reload, cx),
            _ => Task::none(),
        }
    }

    fn handle_alt_key(&mut self, named: Option<Named>, ch: &str, cx: &mut Cx<Msg>) -> Task<Msg> {
        match named {
            Some(Named::ArrowLeft) => self.update(Msg::Back, cx),
            Some(Named::ArrowRight) => self.update(Msg::Forward, cx),
            Some(Named::ArrowUp) => self.update(Msg::Up, cx),
            _ if ch == "d" => self.update(Msg::EditPath, cx),
            _ => Task::none(),
        }
    }

    fn handle_captured_key(
        &mut self,
        named: Option<Named>,
        shift: bool,
        cx: &mut Cx<Msg>,
    ) -> Task<Msg> {
        match named {
            Some(Named::Escape) => {
                if self.path_edit.is_some() {
                    return self.update(Msg::PathCancel, cx);
                }
                if !self.search_text.is_empty() {
                    return self.update(Msg::SearchClear, cx);
                }
                cx.close();
                Task::none()
            }
            Some(Named::Tab) => {
                if shift {
                    operation::focus_previous()
                } else {
                    operation::focus_next()
                }
            }
            _ => Task::none(),
        }
    }

    fn handle_list_key(
        &mut self,
        named: Option<Named>,
        text: Option<&str>,
        ctrl: bool,
        shift: bool,
        cx: &mut Cx<Msg>,
    ) -> Task<Msg> {
        match named {
            Some(Named::Escape) => cx.close(),
            Some(Named::Backspace) => return self.update(Msg::Back, cx),
            Some(Named::F4) => return self.update(Msg::EditPath, cx),
            Some(Named::F5) => return self.update(Msg::Reload, cx),
            Some(Named::Tab) => {
                return if shift {
                    operation::focus_previous()
                } else {
                    operation::focus_next()
                };
            }
            Some(Named::Enter) => {
                if let Some(i) = self.model.focus
                    && self.model.item(i).is_some_and(|x| x.entry.is_dir())
                {
                    return self.handle_view_event(ViewEvent::Activate(i), cx);
                }
                return self.confirm(cx);
            }
            Some(
                n @ (Named::ArrowUp
                | Named::ArrowDown
                | Named::ArrowLeft
                | Named::ArrowRight
                | Named::Home
                | Named::End
                | Named::PageUp
                | Named::PageDown),
            ) => self.handle_arrow(n, ctrl, shift),
            _ => self.jump_typed(text),
        }
        Task::none()
    }

    fn jump_typed(&mut self, text: Option<&str>) {
        if let Some(t) = text
            && !t.is_empty()
            && !t.chars().any(char::is_control)
        {
            self.list_focused = true;
            if self.model.jump(t, self.is_dir_mode()).is_some() {
                self.sync_save_name_from_selection();
                self.show_focused();
            }
        }
    }

    fn handle_arrow(&mut self, named: Named, ctrl: bool, shift: bool) {
        let len = self.model.len();
        if len == 0 {
            return;
        }
        let cols = fileview::columns_count(self.prefs.view, self.view_bounds.width) as isize;
        let cur = self.model.focus.unwrap_or(0) as isize;
        let next = match named {
            Named::ArrowLeft => cur - 1,
            Named::ArrowRight => cur + 1,
            Named::ArrowUp => cur - cols,
            Named::ArrowDown => cur + cols,
            Named::Home => 0,
            Named::End => len as isize - 1,
            Named::PageUp => cur - cols * 6,
            Named::PageDown => cur + cols * 6,
            _ => cur,
        }
        .clamp(0, len as isize - 1) as usize;
        self.list_focused = true;
        self.model
            .choose(next, ctrl, shift, self.is_multiple(), self.is_dir_mode());
        self.sync_save_name_from_selection();
        self.show_focused();
    }
}
