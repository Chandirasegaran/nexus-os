//! Keyboard navigation and shortcuts for `nexus-portal-files`.

use crate::app::{Msg, NO_FIELD, PickerApp, SAVE_NAME_ID, SEARCH_ID};
use crate::fileview::{self, ViewEvent};
use crate::store::ViewMode;
use iced::Task;
use iced::keyboard::{Key, key::Named};
use iced::widget::operation;
use nexus_app::{App, Cx, KeyPress};
use nexus_portal::picker::PickerMode;

/// Everything the keyboard can reach, in Tab order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Control {
    Place(usize),
    List,
    Name,
    Filter,
    Choice(usize),
    Cancel,
    Accept,
}

impl PickerApp {
    pub fn controls(&self) -> Vec<Control> {
        let mut all: Vec<Control> = (0..self.places.len()).map(Control::Place).collect();
        all.push(Control::List);
        if matches!(self.request.mode, PickerMode::SaveFile { .. }) {
            all.push(Control::Name);
        }
        if !self.request.filters.is_empty() {
            all.push(Control::Filter);
        }
        all.extend((0..self.choices.len()).map(Control::Choice));
        all.push(Control::Cancel);
        if self.can_accept() {
            all.push(Control::Accept);
        }
        all
    }

    pub fn control(&self) -> Option<Control> {
        self.ring.at.and_then(|i| self.controls().get(i).copied())
    }

    /// Give the keyboard to `control`; text fields lose it unless it is one.
    pub fn focus_on(&mut self, control: Control) -> Task<Msg> {
        self.ring.at = self.controls().iter().position(|&c| c == control);
        operation::focus(if control == Control::Name {
            SAVE_NAME_ID
        } else {
            NO_FIELD
        })
    }

    fn step_focus(&mut self, back: bool) -> Task<Msg> {
        let controls = self.controls();
        self.ring.step(if back { -1 } else { 1 }, controls.len());
        match self.control() {
            Some(control) => self.focus_on(control),
            None => Task::none(),
        }
    }

    /// What Enter or Space does on a control that is not the list.
    fn pressed_control(&self) -> Option<Msg> {
        Some(match self.control()? {
            Control::List | Control::Name => return None,
            Control::Place(i) => Msg::Place(i),
            Control::Filter => Msg::PickFilterMenu,
            Control::Choice(i) if self.choices.get(i)?.options.is_empty() => Msg::ToggleChoice(i),
            Control::Choice(i) => Msg::PickChoiceMenu(i),
            Control::Cancel => Msg::Cancel,
            Control::Accept => Msg::Confirm,
        })
    }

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
        if named == Some(Named::Tab) {
            return self.step_focus(shift);
        }
        if press.captured {
            return self.handle_captured_key(named, cx);
        }
        // The name field has no `on_submit`: the same Enter would reach the
        // question it opens and answer it.
        if named == Some(Named::Enter) && self.control() == Some(Control::Name) {
            return self.confirm(cx);
        }
        if matches!(named, Some(Named::Enter | Named::Space))
            && let Some(message) = self.pressed_control()
        {
            return self.update(message, cx);
        }
        self.handle_list_key(named, press.text.as_deref(), ctrl, shift, cx)
    }

    fn handle_ctrl_key(&mut self, ch: &str, captured: bool, cx: &mut Cx<Msg>) -> Task<Msg> {
        match ch {
            "h" => self.update(Msg::ToggleHidden, cx),
            "1" => self.show_as(ViewMode::Grid, cx),
            "2" => self.show_as(ViewMode::List, cx),
            "l" => self.update(Msg::EditPath, cx),
            "f" => operation::focus(SEARCH_ID),
            "n" => self.update(Msg::OpenNewFolder, cx),
            "a" if !captured => {
                self.model
                    .select_all(self.is_multiple(), self.is_dir_mode());
                Task::none()
            }
            "r" => self.update(Msg::Reload, cx),
            _ => Task::none(),
        }
    }

    fn show_as(&mut self, view: ViewMode, cx: &mut Cx<Msg>) -> Task<Msg> {
        if self.prefs.view == view {
            return Task::none();
        }
        self.update(Msg::ToggleView, cx)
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

    fn handle_captured_key(&mut self, named: Option<Named>, cx: &mut Cx<Msg>) -> Task<Msg> {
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
            ) => return self.handle_arrow(n, ctrl, shift),
            _ => return self.jump_typed(text),
        }
        Task::none()
    }

    fn jump_typed(&mut self, text: Option<&str>) -> Task<Msg> {
        if let Some(t) = text
            && !t.is_empty()
            && !t.chars().any(char::is_control)
        {
            if self.model.jump(t, self.is_dir_mode()).is_some() {
                self.sync_save_name_from_selection();
                self.show_focused();
            }
            return self.focus_on(Control::List);
        }
        Task::none()
    }

    fn handle_arrow(&mut self, named: Named, ctrl: bool, shift: bool) -> Task<Msg> {
        let len = self.model.len();
        if len == 0 {
            return Task::none();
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
        self.model
            .choose(next, ctrl, shift, self.is_multiple(), self.is_dir_mode());
        self.sync_save_name_from_selection();
        self.show_focused();
        self.focus_on(Control::List)
    }
}
