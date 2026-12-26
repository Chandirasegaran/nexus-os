//! Search from the task bar: a calm list above a large field, growing out of
//! the box in the bar (`docs/search-and-desktop-menu.md`).

use super::{Input, Panel, Place, Press, Room};
use crate::{
    app::{Data, Message},
    bar,
    effect::Effect,
    recent,
    search::{Hit, Picture},
};
use iced::{
    Alignment, Border, Element, Length, Padding,
    keyboard::{Key, key::Named},
    widget::{Space, column, container, mouse_area, row, text},
};
use nexus_motion::EASE;
use nexus_ui::{Kind, Ui, glyph, nav::Ring};
use std::{cell::Cell, time::Instant};

pub const FIELD: &str = "find-search";

const WIDTH: f32 = 520.0;
const ROW: f32 = 52.0;
const FIELD_H: f32 = 60.0;
const PAD: f32 = 8.0;
/// Between the panel and the task bar.
const GAP: f32 = 8.0;
/// The box in the bar, which the panel grows out of.
const BOX_H: f32 = 36.0;
/// Seconds: the panel grows, the rows follow, the height settles.
const OPEN: f32 = 0.17;
const LEAVE: f32 = 0.14;
const ROWS_AFTER: f32 = 0.05;
const SETTLE: f32 = 0.12;

/// One line of the "more" list of a row.
struct Choice {
    label: &'static str,
    effect: Effect,
}

pub struct Find {
    query: String,
    hits: Vec<Hit>,
    /// Nothing has been used yet.
    nothing: bool,
    chosen: usize,
    /// The first row in view.
    top: usize,
    most: Cell<usize>,
    more: Option<(Vec<Choice>, Ring)>,
    motion: bool,
    opened: Instant,
    leaving: Option<Instant>,
    /// The height being left and when, for a smooth change.
    from: f32,
    to: f32,
    changed: Instant,
}

fn eased(since: Instant, delay: f32, length: f32) -> f32 {
    let t = (since.elapsed().as_secs_f32() - delay) / length;
    EASE.solve(f64::from(t.clamp(0.0, 1.0))) as f32
}

fn mix(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

impl Find {
    pub fn new(data: &Data) -> Self {
        let mut panel = Self::empty(data);
        panel.refresh(data);
        panel
    }

    fn empty(data: &Data) -> Self {
        Self {
            query: String::new(),
            hits: Vec::new(),
            nothing: false,
            chosen: 0,
            top: 0,
            most: Cell::new(recent::MOST),
            more: None,
            motion: nexus_ui::motion::policy(data.settings.appearance.reduce_motion)
                == nexus_motion::Policy::Full,
            opened: Instant::now(),
            leaving: None,
            from: 0.0,
            to: 0.0,
            changed: Instant::now(),
        }
    }

    /// How far out of the box the panel is, and how far in its rows are.
    fn progress(&self) -> (f32, f32) {
        if !self.motion {
            return (1.0, 1.0);
        }
        match self.leaving {
            Some(at) => {
                let p = 1.0 - eased(at, 0.0, LEAVE);
                (p, p * p)
            }
            None => (
                eased(self.opened, 0.0, OPEN),
                eased(self.opened, ROWS_AFTER, OPEN - ROWS_AFTER),
            ),
        }
    }

    /// The box in the bar: its left edge and width, if it has one.
    fn field_box(data: &Data, room: Room) -> Option<(f32, f32)> {
        let layout = bar::layout(data, room.width, data.tasks().len());
        (layout.search_w > 0.0).then(|| (layout.search_x(), layout.search_w))
    }

    /// Where the panel's left edge and width are now.
    fn across(&self, data: &Data, room: Room) -> (f32, f32) {
        let width = WIDTH.min(room.width - 2.0 * GAP);
        let (bx, bw) =
            Self::field_box(data, room).unwrap_or(((room.width - width) / 2.0, width * 0.6));
        let x = (bx + bw / 2.0 - width / 2.0).clamp(GAP, (room.width - width - GAP).max(GAP));
        let p = self.progress().0;
        (mix(bx, x, p), mix(bw, width, p))
    }

    fn rows(&self) -> usize {
        self.more
            .as_ref()
            .map_or(self.hits.len(), |(choices, _)| choices.len() + 1)
    }

    /// The height the list wants.
    fn list_height(&self) -> f32 {
        let shown = self.rows().min(self.most.get());
        let hint = if self.nothing && self.query.is_empty() && self.more.is_none() {
            28.0
        } else {
            0.0
        };
        if shown == 0 {
            hint
        } else {
            shown as f32 * ROW + 2.0 * PAD + hint
        }
    }

    /// The list's height on its way to what it wants.
    fn settling(&self) -> f32 {
        if !self.motion {
            return self.to;
        }
        mix(self.from, self.to, eased(self.changed, 0.0, SETTLE))
    }

    /// The rows have changed. Noted here rather than while drawing, so that
    /// frames are asked for while the height moves.
    fn resize(&mut self) {
        let want = self.list_height();
        if want != self.to {
            // The first picture has nothing to come from.
            self.from = if self.to == 0.0 {
                want
            } else {
                self.settling()
            };
            self.to = want;
            self.changed = Instant::now();
        }
    }

    fn set_query(&mut self, query: String, data: &Data) {
        self.query = query;
        self.more = None;
        self.chosen = 0;
        self.top = 0;
        self.refresh(data);
    }

    fn choose(&mut self, at: usize) {
        self.chosen = at.min(self.hits.len().saturating_sub(1));
        let most = self.most.get().max(1);
        self.top = self
            .top
            .clamp(self.chosen.saturating_sub(most - 1), self.chosen);
    }

    fn step(&mut self, by: i32) {
        let n = self.hits.len();
        if n > 0 {
            let at = (self.chosen as i64 + i64::from(by)).rem_euclid(n as i64);
            self.choose(at as usize);
        }
    }

    /// Start another one, where that means something.
    fn another(hit: &Hit, data: &Data) -> Option<Effect> {
        match (&hit.used, &hit.effect) {
            (_, Effect::Launch(id)) => data.apps.get(id).map(|a| Effect::Exec(a.new_window())),
            (_, Effect::OpenPath(p)) if p.is_dir() => Some(Effect::Exec(vec![
                "nexus-files".into(),
                p.to_string_lossy().into_owned(),
            ])),
            _ => None,
        }
    }

    fn choices(&self, hit: &Hit, data: &Data) -> Vec<Choice> {
        let mut out = vec![Choice {
            label: "Open",
            effect: hit.effect.clone(),
        }];
        if let Some(effect) = Self::another(hit, data) {
            out.push(Choice {
                label: "Open in a new window",
                effect,
            });
        }
        match &hit.effect {
            Effect::OpenPath(path) => {
                if let Some(dir) = path.parent() {
                    out.push(Choice {
                        label: "Open its folder",
                        effect: Effect::Exec(vec![
                            "nexus-files".into(),
                            dir.to_string_lossy().into_owned(),
                        ]),
                    });
                }
                out.push(Choice {
                    label: "Copy path",
                    effect: Effect::Copy(path.to_string_lossy().into_owned()),
                });
            }
            Effect::Launch(id) => {
                let pinned = data
                    .settings
                    .taskbar
                    .pins
                    .iter()
                    .any(|p| data.apps.get(p).is_some_and(|a| a.id == *id));
                out.push(Choice {
                    label: if pinned {
                        "Unpin from task bar"
                    } else {
                        "Pin to task bar"
                    },
                    effect: Effect::Pin {
                        id: id.clone(),
                        taskbar: true,
                        on: !pinned,
                    },
                });
            }
            _ => {}
        }
        // Only the list of what was used has something to take off it.
        if self.query.is_empty()
            && !self.nothing
            && let Some((kind, id)) = &hit.used
        {
            out.push(Choice {
                label: "Remove from this list",
                effect: Effect::Forget(*kind, id.clone()),
            });
        }
        out
    }

    fn open_more(&mut self, at: usize, data: &Data) {
        self.choose(at);
        if let Some(hit) = self.hits.get(self.chosen) {
            self.more = Some((self.choices(hit, data), Ring::first()));
        }
        self.resize();
    }

    /// What Enter does, in a word.
    fn verb(&self) -> &'static str {
        match self.hits.get(self.chosen).map(|h| &h.effect) {
            Some(Effect::Copy(_)) => "Copy",
            Some(Effect::Run(_)) => "Run",
            Some(Effect::OpenUrl(_)) => "Search the web",
            _ => "Open",
        }
    }

    fn enter(&mut self) -> Vec<Effect> {
        if let Some((choices, ring)) = &self.more {
            let effect = choices.get(ring.at.unwrap_or(0)).map(|c| c.effect.clone());
            self.more = None;
            self.resize();
            return effect.into_iter().collect();
        }
        self.hits
            .get(self.chosen)
            .map(|h| h.effect.clone())
            .into_iter()
            .collect()
    }

    fn line<'a>(&'a self, data: &'a Data, ui: Ui, at: usize) -> Element<'a, Message> {
        let hit = &self.hits[at];
        let chosen = at == self.chosen;
        let picture: Element<'a, Message> = match &hit.picture {
            Picture::App(id) => data.icons.get(id).view(30.0, ui.alpha),
            Picture::File(id) => container(crate::flyouts::start::file_picture(*id, 28.0))
                .center(30)
                .into(),
            Picture::Symbol(path) => container(glyph::line(path, 22.0, ui.ink()))
                .center(30)
                .into(),
            Picture::Thumb(picture) => container(iced::widget::image(picture.clone()).width(30))
                .center(30)
                .into(),
        };
        // Results say which group they are of, recent rows when they were used.
        let second = if hit.group == recent::GROUP {
            hit.detail.clone()
        } else if hit.detail.is_empty() {
            hit.group.to_owned()
        } else {
            format!("{} \u{2022} {}", hit.detail, hit.group)
        };
        let one = |s: String, size: f32, colour| {
            container(
                text(s)
                    .size(size)
                    .color(colour)
                    .wrapping(text::Wrapping::None),
            )
            .width(Length::Fill)
            .clip(true)
        };
        let accent = ui.accent();
        let bar = container(Space::new().width(3).height(24)).style(move |_| container::Style {
            background: chosen.then_some(accent.into()),
            border: iced::border::rounded(2),
            ..container::Style::default()
        });
        let mut content = row![
            bar,
            picture,
            column![
                one(hit.label.clone(), 14.0, ui.ink()),
                one(second, 12.0, ui.mute())
            ]
            .spacing(2)
            .width(Length::Fill),
        ]
        .spacing(10)
        .align_y(Alignment::Center);
        if chosen {
            content = content.push(ui.icon_button(
                text("\u{2022}\u{2022}\u{2022}").size(12).color(ui.ink()),
                Some(Message::Input(Input::More(at))),
                false,
                false,
            ));
            if let Some(effect) = Self::another(hit, data) {
                content = content.push(ui.icon_button(
                    glyph::line(glyph::MAXIMIZE, 16.0, ui.ink()),
                    Some(Message::Do(effect)),
                    false,
                    false,
                ));
            }
        }
        let fill = ui.hover();
        let body = container(content)
            .width(Length::Fill)
            .height(ROW)
            .align_y(Alignment::Center)
            .padding(Padding {
                right: 8.0,
                ..Padding::ZERO
            })
            .style(move |_| container::Style {
                background: chosen.then_some(fill.into()),
                border: iced::border::rounded(10),
                ..container::Style::default()
            });
        mouse_area(body)
            .on_enter(Message::Input(Input::Tab(at as i32)))
            .on_release(Message::Input(Input::Activate(at)))
            .on_right_release(Message::Input(Input::More(at)))
            .interaction(iced::mouse::Interaction::Pointer)
            .into()
    }

    fn list<'a>(&'a self, data: &'a Data, ui: Ui) -> Element<'a, Message> {
        let mut list = column![].padding(PAD);
        if let Some((choices, ring)) = &self.more {
            let name = self.hits.get(self.chosen).map(|h| h.label.as_str());
            list = list.push(
                container(
                    text(name.unwrap_or_default())
                        .size(13)
                        .color(ui.mute())
                        .wrapping(text::Wrapping::None),
                )
                .height(ROW)
                .align_y(Alignment::Center)
                .padding([0, 12])
                .clip(true),
            );
            for (i, choice) in choices.iter().enumerate() {
                list = list.push(
                    ui.row_button(
                        text(choice.label),
                        Some(Message::Input(Input::Activate(i))),
                        false,
                        ring.is(i),
                    )
                    .height(ROW),
                );
            }
            return list.into();
        }
        let most = self.most.get();
        for at in (self.top..self.hits.len()).take(most) {
            list = list.push(self.line(data, ui, at));
        }
        if self.nothing && self.query.is_empty() {
            list = list.push(
                container(
                    ui.muted("Type an app, a file, a setting or a sum.")
                        .size(13),
                )
                .height(28)
                .align_y(Alignment::Center)
                .padding([0, 12]),
            );
        }
        list.into()
    }
}

impl Panel for Find {
    fn view<'a>(&'a self, data: &'a Data, ui: Ui, room: Room) -> Element<'a, Message> {
        let room_for = ((room.height - FIELD_H - 2.0 * PAD - 2.0 * GAP) / ROW) as usize;
        self.most.set(room_for.clamp(1, recent::MOST));
        let (p, rows) = self.progress();
        let (_, width) = self.across(data, room);
        let full = WIDTH.min(room.width - 2.0 * GAP);
        let list = self.settling();
        let height = mix(BOX_H, list + FIELD_H, p);

        let field = ui
            .spot_field("Search", &self.query)
            .size(18)
            .id(FIELD)
            .on_input(|t| Message::Input(Input::Text(t)));
        let open = ui.button(
            self.verb(),
            Kind::Solid,
            Some(Message::Input(Input::Go)),
            false,
        );
        let surface = ui.surface();
        let line = ui.line();
        let entry = container(
            row![
                glyph::line(glyph::SEARCH, 18.0, ui.mute()),
                container(field).width(Length::Fill),
                open
            ]
            .spacing(10)
            .align_y(Alignment::Center),
        )
        .padding(Padding {
            left: 14.0,
            right: 6.0,
            ..Padding::ZERO
        })
        .width(Length::Fill)
        .height(Length::Fill)
        .align_y(Alignment::Center)
        .style(move |_| container::Style {
            background: Some(surface.into()),
            border: Border {
                radius: 12.0.into(),
                width: 1.0,
                color: line,
            },
            ..container::Style::default()
        });
        let rows_ui = ui.faded(rows);
        // Anchored below: a growing panel uncovers the rows from the field up.
        let content = column![
            container(self.list(data, rows_ui))
                .width(Length::Fill)
                .height(list)
                .clip(true),
            container(entry).height(FIELD_H).padding(6),
        ]
        .width(full);
        let inner = container(content)
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(Alignment::Center)
            .align_y(Alignment::End)
            .clip(true);
        let panel = ui.panel(inner, 16.0).width(width).height(height);
        container(panel)
            .padding(Padding {
                bottom: GAP * p,
                ..Padding::ZERO
            })
            .into()
    }

    fn place(&self, data: &Data, room: Room) -> Place {
        Place {
            x: Alignment::Start,
            y: Alignment::End,
            margin: (self.across(data, room).0, 0.0),
        }
    }

    fn key(&mut self, press: &Press, data: &Data) -> Vec<Effect> {
        if press.is(Named::Enter) {
            return if press.modifiers.shift()
                && self.more.is_none()
                && let Some(effect) = self
                    .hits
                    .get(self.chosen)
                    .and_then(|h| Self::another(h, data))
            {
                vec![effect]
            } else {
                self.enter()
            };
        }
        if let Some((choices, ring)) = &mut self.more {
            if press.is(Named::ArrowLeft) {
                self.more = None;
                self.resize();
            } else {
                ring.key(&press.key, press.modifiers, choices.len(), 1);
            }
            return Vec::new();
        }
        let menu = press.is(Named::ContextMenu)
            || (press.is(Named::F10) && press.modifiers.shift())
            || (press.is(Named::ArrowRight) && self.query.is_empty());
        if menu {
            self.open_more(self.chosen, data);
        } else if press.is(Named::ArrowDown) {
            self.step(1);
        } else if press.is(Named::ArrowUp) {
            self.step(-1);
        } else if let Key::Named(Named::Tab) = press.key {
            self.step(if press.modifiers.shift() { -1 } else { 1 });
        }
        Vec::new()
    }

    fn input(&mut self, input: Input, data: &Data) -> Vec<Effect> {
        match input {
            Input::Text(t) => self.set_query(t, data),
            Input::Early(t) => self.set_query(format!("{}{t}", self.query), data),
            Input::Tab(at) if self.more.is_none() => self.choose(at.max(0) as usize),
            Input::More(at) => self.open_more(at, data),
            Input::Activate(at) => {
                match &mut self.more {
                    Some((_, ring)) => ring.at = Some(at),
                    None => self.choose(at),
                }
                return self.enter();
            }
            Input::Go => return self.enter(),
            _ => {}
        }
        Vec::new()
    }

    fn refresh(&mut self, data: &Data) {
        let start = Instant::now();
        if self.query.trim().is_empty() {
            (self.hits, self.nothing) = recent::rows(data);
        } else {
            self.hits = data.search(&self.query);
        }
        if std::env::var_os("NEXUS_DEBUG_SEARCH").is_some() {
            eprintln!(
                "find {:?}: {} rows in {:?}: {}",
                self.query,
                self.hits.len(),
                start.elapsed(),
                self.hits
                    .iter()
                    .map(|h| h.label.as_str())
                    .collect::<Vec<_>>()
                    .join(" | ")
            );
        }
        self.choose(self.chosen);
        self.resize();
    }

    fn field(&self) -> Option<&'static str> {
        Some(FIELD)
    }

    fn animating(&self) -> bool {
        let moving = |since: Instant, length: f32| since.elapsed().as_secs_f32() < length;
        self.motion
            && (moving(self.opened, OPEN)
                || self.leaving.is_some_and(|at| moving(at, LEAVE))
                || moving(self.changed, SETTLE))
    }

    fn back(&mut self, _: &Data) -> Option<Vec<Effect>> {
        let was = self.more.take();
        self.resize();
        was.map(|_| Vec::new())
    }

    fn leave(&mut self) -> Option<u64> {
        self.motion.then(|| {
            self.leaving = Some(Instant::now());
            (LEAVE * 1000.0) as u64
        })
    }
}
