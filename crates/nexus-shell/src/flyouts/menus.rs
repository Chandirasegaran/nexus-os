//! Lists of actions: context menus, the power menu and the "are you sure" of
//! ending a session.

use super::{Panel, Place, Press, Room};
use crate::{
    app::{Data, Message},
    effect::Effect,
    session::{self, Verb},
};
use iced::{Alignment, Element, keyboard::key::Named};
use nexus_ui::{
    MenuItem, Ui,
    nav::{Act, Ring},
};

pub struct Menu {
    items: Vec<MenuItem<Effect>>,
    ring: Ring,
    x: f32,
    /// From the top; `None` for just above the task bar.
    y: Option<f32>,
}

impl Menu {
    const WIDTH: f32 = 232.0;

    pub fn new(items: Vec<MenuItem<Effect>>, x: f32, y: Option<f32>) -> Self {
        Self {
            items,
            ring: Ring::default(),
            x,
            y,
        }
    }

    /// Win+X. `update`: one waits, so installing can go with the restart.
    pub fn power(update: bool) -> Self {
        let mut items = Vec::new();
        if session::can_lock() {
            items.push(MenuItem::new("Lock", Effect::Session(Verb::Lock)));
        }
        for verb in [Verb::SignOut, Verb::Sleep, Verb::Restart, Verb::ShutDown] {
            items.push(MenuItem::new(verb.label(), Effect::Session(verb)));
        }
        if update && crate::apps::in_path("nexus-update") {
            for (label, then) in [
                ("Update and restart", "--restart"),
                ("Update and shut down", "--shutdown"),
            ] {
                items.push(MenuItem::new(
                    label,
                    Effect::Exec(vec!["nexus-update".into(), "apply".into(), then.into()]),
                ));
            }
        }
        if nexus_system::boot::offered() && crate::apps::in_path("nexus-settings") {
            items.push(MenuItem::new(
                "Restart into\u{2026}",
                Effect::Exec(
                    ["nexus-settings", "--page", "boot"]
                        .map(String::from)
                        .to_vec(),
                ),
            ));
        }
        if crate::apps::in_path("nexus-tasks") {
            items.push(MenuItem::new(
                "Task manager",
                Effect::Exec(vec!["nexus-tasks".into()]),
            ));
        }
        items.push(MenuItem::new(
            "Show desktop",
            Effect::Action("show-desktop".into()),
        ));
        items.push(MenuItem::new(
            "Run a command",
            Effect::Open(super::Kind::Run),
        ));
        let mut menu = Self::new(items, 8.0, None);
        menu.ring = Ring::first();
        menu
    }
}

impl Panel for Menu {
    fn view<'a>(&'a self, _: &'a Data, ui: Ui, _: Room) -> Element<'a, Message> {
        let items: Vec<MenuItem<Message>> = self
            .items
            .iter()
            .map(|i| {
                let then = Effect::Chain(vec![Effect::Close, i.message.clone()]);
                MenuItem::new(i.label.clone(), Message::Do(then))
            })
            .collect();
        ui.menu(&items, self.ring.at, Self::WIDTH)
    }

    fn place(&self, _: &Data, room: Room) -> Place {
        let x = self.x.min(room.width - Self::WIDTH - 8.0).max(8.0);
        match self.y {
            Some(y) => {
                let height = self.items.len() as f32 * 36.0 + 12.0;
                Place {
                    x: Alignment::Start,
                    y: Alignment::Start,
                    margin: (x, y.min(room.height - height - 8.0).max(6.0)),
                }
            }
            None => Place::bottom(Alignment::Start, x),
        }
    }

    fn key(&mut self, press: &Press, _: &Data) -> Vec<Effect> {
        match self
            .ring
            .key(&press.key, press.modifiers, self.items.len(), 1)
        {
            Act::Activate(i) => vec![Effect::Close, self.items[i].message.clone()],
            _ => Vec::new(),
        }
    }
}

/// Before ending the session with programs still open or blocking it.
pub struct Confirm {
    verb: Verb,
    blockers: Vec<String>,
    focus: usize,
}

impl Confirm {
    pub fn new(verb: Verb, blockers: Vec<String>) -> Self {
        Self {
            verb,
            blockers,
            focus: 0,
        }
    }
}

impl Panel for Confirm {
    fn view<'a>(&'a self, _: &'a Data, ui: Ui, _: Room) -> Element<'a, Message> {
        let body = format!(
            "These are still busy or open:\n{}",
            self.blockers
                .iter()
                .take(8)
                .map(|b| format!("• {b}"))
                .collect::<Vec<_>>()
                .join("\n")
        );
        ui.dialog(
            format!("{} now?", self.verb.label()),
            body,
            vec![
                ("Cancel", Message::CloseFlyout),
                (self.verb.label(), Message::Do(Effect::Confirmed(self.verb))),
            ],
            self.focus,
        )
    }

    fn place(&self, _: &Data, room: Room) -> Place {
        Place::centre(room.height * 0.25)
    }

    fn key(&mut self, press: &Press, _: &Data) -> Vec<Effect> {
        if press.is(Named::Tab) || press.is(Named::ArrowLeft) || press.is(Named::ArrowRight) {
            self.focus = 1 - self.focus;
        } else if press.is(Named::Enter) || press.is(Named::Space) {
            return if self.focus == 1 {
                vec![Effect::Close, Effect::Confirmed(self.verb)]
            } else {
                vec![Effect::Close]
            };
        }
        Vec::new()
    }
}
