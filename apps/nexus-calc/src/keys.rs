//! Keyboard handling across all seven calculator modes and the history list.

use crate::app::{Calculator, Msg};
use iced::{
    Task,
    keyboard::{Key, key::Named},
    widget::operation,
};
use nexus_app::{App, Cx, KeyPress};
use nexus_calc::dates::DateTask;
use nexus_calc::model::{Mode, Press};
use nexus_calc::money::MoneyTask;

impl Calculator {
    pub fn typed(&mut self, k: KeyPress, cx: &mut Cx<Msg>) -> Task<Msg> {
        let named = match k.key {
            Key::Named(n) => Some(n),
            _ => None,
        };
        if k.modifiers.control() {
            return self.ctrl_key(&k, cx);
        }
        if k.modifiers.alt() || k.modifiers.logo() {
            return Task::none();
        }
        if matches!(self.calc.mode, Mode::Date | Mode::Money | Mode::Graph) {
            return self.form_key(named, &k, cx);
        }
        if let Some(at) = self.past {
            return self.history_key(named, &k.key, at, cx);
        }
        self.pad_key(named, &k, cx)
    }

    fn ctrl_key(&mut self, k: &KeyPress, cx: &mut Cx<Msg>) -> Task<Msg> {
        let mode = self.calc.mode;
        let text_mode = matches!(mode, Mode::Date | Mode::Money | Mode::Graph);
        let c = match &k.key {
            Key::Character(c) => c.as_str(),
            _ => "",
        };
        let msg = match c {
            "1" | "2" | "3" | "4" | "5" | "6" | "7" => {
                let i = c.parse::<usize>().unwrap_or(1) - 1;
                Some(Msg::Mode(Mode::ALL[i]))
            }
            "h" => Some(Msg::ToggleHistory),
            "d" if mode == Mode::Date => Some(Msg::Shift(!self.calc.dates.back)),
            "c" if !text_mode => Some(Msg::Copy(false)),
            "c" => (!k.captured).then_some(Msg::Copy(false)),
            "g" => Some(Msg::Copy(true)),
            "v" if !text_mode => Some(Msg::Paste),
            "m" if !text_mode => Some(Msg::Press(Press::MemoryClear)),
            "r" if !text_mode => Some(Msg::Press(Press::MemoryRecall)),
            "p" if !text_mode => Some(Msg::Press(Press::MemoryAdd)),
            "u" if !text_mode => Some(Msg::Press(Press::MemorySubtract)),
            "e" if !text_mode => Some(Msg::Press(Press::ClearEntry)),
            "+" | "=" if mode == Mode::Graph => Some(Msg::GraphZoom(0.75, 0.5, 0.5)),
            "-" if mode == Mode::Graph => Some(Msg::GraphZoom(1.333, 0.5, 0.5)),
            "0" if mode == Mode::Graph => Some(Msg::GraphReset),
            _ => None,
        };
        match msg {
            Some(m) => self.update(m, cx),
            None => Task::none(),
        }
    }

    fn form_key(&mut self, named: Option<Named>, k: &KeyPress, cx: &mut Cx<Msg>) -> Task<Msg> {
        match named {
            Some(Named::Tab) if k.modifiers.shift() => operation::focus_previous(),
            Some(Named::Tab) => operation::focus_next(),
            Some(Named::PageUp | Named::PageDown) if self.calc.mode == Mode::Date => {
                let all = [DateTask::Between, DateTask::Shift, DateTask::Age];
                let at = all
                    .iter()
                    .position(|t| *t == self.calc.dates.task)
                    .unwrap_or(0);
                let step = if named == Some(Named::PageUp) { 2 } else { 1 };
                self.update(Msg::Task(all[(at + step) % 3]), cx)
            }
            Some(Named::PageUp | Named::PageDown) if self.calc.mode == Mode::Money => {
                let all = MoneyTask::ALL;
                let at = all
                    .iter()
                    .position(|t| *t == self.calc.money.task)
                    .unwrap_or(0);
                let step = if named == Some(Named::PageUp) { 3 } else { 1 };
                self.update(Msg::MoneyTask(all[(at + step) % 4]), cx)
            }
            _ => Task::none(),
        }
    }

    fn history_key(
        &mut self,
        named: Option<Named>,
        key: &Key,
        at: usize,
        cx: &mut Cx<Msg>,
    ) -> Task<Msg> {
        let len = self.calc.history.list.len();
        let msg = match (named, key) {
            (Some(Named::ArrowDown), _) => {
                self.past = Some((at + 1).min(len.saturating_sub(1)));
                return Task::none();
            }
            (Some(Named::ArrowUp), _) => {
                self.past = Some(at.saturating_sub(1));
                return Task::none();
            }
            (Some(Named::Enter), _) => Some(Msg::Use(at)),
            (Some(Named::Delete), _) => Some(Msg::Delete(at)),
            (Some(Named::Space), _) => Some(Msg::PastMenu(at)),
            (_, Key::Character(c)) if c == "p" => Some(Msg::Pin(at)),
            _ => None,
        };
        if matches!(named, Some(Named::Escape | Named::F6)) {
            self.past = None;
            self.history_open = false;
            return Task::none();
        }
        match msg {
            Some(m) => self.update(m, cx),
            None => Task::none(),
        }
    }

    fn pad_key(&mut self, named: Option<Named>, k: &KeyPress, cx: &mut Cx<Msg>) -> Task<Msg> {
        if let Some(task) = self.ring_or_history_key(named, k, cx) {
            return task;
        }
        let press = match named {
            Some(Named::Enter) => Press::Equals,
            Some(Named::Backspace) => Press::Back,
            Some(Named::Delete) => Press::Delete,
            Some(Named::ArrowLeft) => Press::Left,
            Some(Named::ArrowRight) => Press::Right,
            Some(Named::Home) => Press::Home,
            Some(Named::End) => Press::End,
            Some(Named::Escape) => Press::Clear,
            Some(Named::F9) => Press::Sign,
            _ => {
                let Some(text) = k
                    .text
                    .as_deref()
                    .filter(|t| !t.chars().any(char::is_control))
                else {
                    return Task::none();
                };
                match text {
                    "=" => Press::Equals,
                    "*" => Press::Put("×".into()),
                    "/" => Press::Put("÷".into()),
                    "-" => Press::Put("−".into()),
                    t => Press::Put(t.into()),
                }
            }
        };
        self.ring = None;
        self.history_open = false;
        self.update(Msg::Press(press), cx)
    }

    fn ring_or_history_key(
        &mut self,
        named: Option<Named>,
        k: &KeyPress,
        cx: &mut Cx<Msg>,
    ) -> Option<Task<Msg>> {
        match named {
            Some(Named::Tab) => {
                let n = self.controls(cx.size).len();
                let step = if k.modifiers.shift() { n.saturating_sub(1) } else { 1 };
                self.ring = Some(match self.ring {
                    Some(i) => (i + step) % n.max(1),
                    None if step == 1 => 0,
                    None => n.saturating_sub(1),
                });
                Some(Task::none())
            }
            Some(Named::F6) => {
                if !self.calc.history.list.is_empty() {
                    self.past = Some(0);
                    self.ring = None;
                    if !self.beside(cx.size.width) {
                        self.history_open = true;
                    }
                }
                Some(Task::none())
            }
            Some(Named::Enter | Named::Space) if self.ring.is_some() => {
                let msg = self
                    .ring
                    .and_then(|i| self.controls(cx.size).into_iter().nth(i));
                Some(match msg {
                    Some(m) => {
                        let ring = self.ring;
                        let task = self.update(m, cx);
                        self.ring = ring;
                        task
                    }
                    None => Task::none(),
                })
            }
            Some(Named::Escape) if self.history_open => {
                self.history_open = false;
                Some(Task::none())
            }
            Some(Named::Escape) if self.ring.take().is_some() => Some(Task::none()),
            _ => None,
        }
    }
}
