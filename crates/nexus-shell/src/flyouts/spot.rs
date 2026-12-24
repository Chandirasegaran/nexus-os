//! The centred search (Win+S).

use super::{Input, Panel, Place, Press, Room, start::hit_row};
use crate::{
    app::{Data, Message},
    effect::Effect,
    search::Hit,
};
use iced::{
    Alignment, Element, Padding,
    keyboard::key::Named,
    widget::{column, container, row},
};
use nexus_ui::{Ui, glyph, nav::Ring};

pub const FIELD: &str = "spot-search";

#[derive(Default)]
pub struct Spot {
    query: String,
    ring: Ring,
    hits: Vec<Hit>,
}

impl Spot {
    /// With what was used last before anything is typed.
    pub fn new(data: &Data) -> Self {
        Self {
            hits: crate::recent::rows(data).0,
            ring: Ring::first(),
            ..Self::default()
        }
    }
}

impl Panel for Spot {
    fn view<'a>(&'a self, data: &'a Data, ui: Ui, room: Room) -> Element<'a, Message> {
        let field = row![
            glyph::line(glyph::SEARCH, 26.0, ui.mute()),
            ui.spot_field("Search", &self.query)
                .id(FIELD)
                .on_input(|t| Message::Input(Input::Text(t)))
        ]
        .spacing(14)
        .align_y(Alignment::Center)
        .padding([0, 20])
        .height(64);
        let mut content = column![field];
        if !self.hits.is_empty() {
            let mut list = column![].padding(8);
            let mut group = "";
            for (i, hit) in self.hits.iter().enumerate() {
                if hit.group != group {
                    group = hit.group;
                    list = list.push(container(ui.muted(group).size(13)).padding(Padding {
                        top: 8.0,
                        left: 12.0,
                        bottom: 4.0,
                        right: 0.0,
                    }));
                }
                list = list.push(hit_row(data, ui, hit, self.ring.is(i), true));
            }
            let most = (room.height * 0.84 - 140.0).max(160.0);
            content = content
                .push(ui.rule())
                .push(container(ui.scroll(list)).max_height(most));
        }
        ui.panel(content, 18.0)
            .width(640.0_f32.min(room.width - 24.0).max(200.0))
            .into()
    }

    fn place(&self, _: &Data, room: Room) -> Place {
        Place::centre(room.height * 0.16)
    }

    fn key(&mut self, press: &Press, _: &Data) -> Vec<Effect> {
        if press.is(Named::Enter) {
            let at = self.ring.at.unwrap_or(0);
            return self
                .hits
                .get(at)
                .map(|h| h.effect.clone())
                .into_iter()
                .collect();
        }
        if press.is(Named::ArrowDown) || press.is(Named::ArrowUp) || press.is(Named::Tab) {
            self.ring
                .key(&press.key, press.modifiers, self.hits.len(), 1);
        }
        Vec::new()
    }

    fn input(&mut self, input: Input, data: &Data) -> Vec<Effect> {
        let text = match input {
            Input::Text(t) => Some(t),
            Input::Early(t) => Some(format!("{}{t}", self.query)),
            _ => None,
        };
        if let Some(t) = text {
            self.query = t;
            self.refresh(data);
            self.ring = Ring::first();
        }
        Vec::new()
    }

    fn refresh(&mut self, data: &Data) {
        let start = std::time::Instant::now();
        self.hits = if self.query.trim().is_empty() {
            crate::recent::rows(data).0
        } else {
            data.search(&self.query)
        };
        if std::env::var_os("NEXUS_DEBUG_SEARCH").is_some() {
            eprintln!(
                "search {:?}: {} hits in {:?} over {} files",
                self.query,
                self.hits.len(),
                start.elapsed(),
                data.indexed()
            );
        }
    }

    fn field(&self) -> Option<&'static str> {
        Some(FIELD)
    }
}
