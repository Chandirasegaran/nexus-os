//! Start: pinned and all apps, recent files, search as you type, and the
//! power and user buttons.

use super::{Input, Panel, Place, Press, Room};
use crate::{
    app::{Data, Message},
    effect::Effect,
    search::{self, Hit, Picture},
    session::{self, Verb},
};
use iced::{
    Alignment, Element, Length, Padding,
    keyboard::key::Named,
    widget::{Space, column, container, mouse_area, row, text},
};
use nexus_ui::{MenuItem, Ui, glyph, nav::Ring};
use std::path::PathBuf;

const COLUMNS: usize = 6;
const WIDTH: f32 = 640.0;
pub const FIELD: &str = "start-search";

pub struct Start {
    query: String,
    all: bool,
    ring: Ring,
    hits: Vec<Hit>,
    recent: Vec<PathBuf>,
}

impl Start {
    pub fn new(data: &Data) -> Self {
        let recent = if data.settings.start.recent {
            crate::recent::files(data, &nexus_config::used::load())
                .into_iter()
                .map(|f| f.1)
                .filter(|p| p.is_file())
                .take(4)
                .collect()
        } else {
            Vec::new()
        };
        Self {
            query: String::new(),
            all: false,
            ring: Ring::default(),
            hits: Vec::new(),
            recent,
        }
    }

    /// The pinned (or all) apps shown, by id.
    fn apps(&self, data: &Data) -> Vec<String> {
        if self.all {
            data.apps.apps.iter().map(|a| a.id.clone()).collect()
        } else {
            data.settings
                .start
                .pins
                .iter()
                .filter_map(|id| data.apps.get(id))
                .map(|a| a.id.clone())
                .collect()
        }
    }

    /// Everything the arrows walk over, in order.
    fn items(&self, data: &Data) -> Vec<Effect> {
        if !self.query.is_empty() {
            return self.hits.iter().map(|h| h.effect.clone()).collect();
        }
        let mut items: Vec<Effect> = self.apps(data).into_iter().map(Effect::Launch).collect();
        if !self.all {
            items.extend(self.recent.iter().cloned().map(Effect::OpenPath));
        }
        items
    }

    fn app_menu(data: &Data, id: &str, at: f32) -> Effect {
        // A pin may name an app by another id than the one it has here.
        let has = |pins: &[String]| {
            pins.iter()
                .any(|p| p == id || data.apps.get(p).is_some_and(|a| a.id == id))
        };
        let pinned_bar = has(&data.settings.taskbar.pins);
        let pinned_start = has(&data.settings.start.pins);
        let pin = |taskbar, on| Effect::Pin {
            id: id.to_owned(),
            taskbar,
            on,
        };
        let app = data.apps.get(id);
        let running = app.is_some_and(|a| {
            data.windows
                .iter()
                .any(|w| data.apps.of_window(&w.app_id).is_some_and(|o| o.id == a.id))
        });
        let mut items = vec![match app {
            Some(app) if running => MenuItem::new("New window", Effect::Exec(app.new_window())),
            _ => MenuItem::new("Open", Effect::Launch(id.to_owned())),
        }];
        for action in app.into_iter().flat_map(|a| a.other_actions()) {
            if let Some(app) = app {
                items.push(MenuItem::new(
                    action.name.clone(),
                    Effect::Exec(app.command_of(&action.exec)),
                ));
            }
        }
        items.extend([
            MenuItem::new(
                if pinned_bar {
                    "Unpin from task bar"
                } else {
                    "Pin to task bar"
                },
                pin(true, !pinned_bar),
            ),
            MenuItem::new(
                if pinned_start {
                    "Unpin from Start"
                } else {
                    "Pin to Start"
                },
                pin(false, !pinned_start),
            ),
        ]);
        // The app manager offers the removal; nothing is removed from here.
        if crate::apps::in_path("nexus-apps") {
            items.push(MenuItem::new(
                "Uninstall",
                Effect::Exec(vec!["nexus-apps".into(), "--uninstall".into(), id.into()]),
            ));
        }
        Effect::Open(super::Kind::Menu {
            items,
            x: at,
            y: Some(120.0),
        })
    }
}

impl Panel for Start {
    fn view<'a>(&'a self, data: &'a Data, ui: Ui, room: Room) -> Element<'a, Message> {
        let field = ui
            .search_field(
                "Search apps, files and settings, or type a sum",
                &self.query,
            )
            .id(FIELD)
            .on_input(|t| Message::Input(Input::Text(t)));
        let mut body = column![].spacing(2);
        if !self.query.is_empty() {
            for (i, hit) in self.hits.iter().enumerate() {
                body = body.push(hit_row(data, ui, hit, self.ring.is(i), false));
            }
        } else {
            let title = if self.all { "All apps" } else { "Pinned" };
            let flip = if self.all {
                "Back to pinned"
            } else {
                "All apps"
            };
            body = body.push(
                row![
                    ui.heading(title),
                    Space::new().width(Length::Fill),
                    ui.button(
                        flip,
                        nexus_ui::Kind::Plain,
                        Some(Message::Input(Input::Tab(i32::from(!self.all)))),
                        false
                    )
                    .height(32)
                ]
                .align_y(Alignment::Center),
            );
            let apps = self.apps(data);
            let menu_at = (room.width - WIDTH) / 2.0 + 120.0;
            let entry = |i: usize, id: &str| {
                let name = data
                    .apps
                    .get(id)
                    .map_or(id.to_owned(), |a| a.entry.name.clone());
                let launch = Message::Do(Effect::Launch(id.to_owned()));
                let menu = Message::Do(Self::app_menu(data, id, menu_at));
                let element: Element<'a, Message> = if self.all {
                    let content = row![data.icons.get(id).view(28.0, ui.alpha), text(name)]
                        .spacing(12)
                        .align_y(Alignment::Center);
                    ui.row_button(content, Some(launch), false, self.ring.is(i))
                        .into()
                } else {
                    let content = column![
                        data.icons.get(id).view(44.0, ui.alpha),
                        text(name)
                            .size(13)
                            .wrapping(text::Wrapping::None)
                            .align_x(Alignment::Center)
                    ]
                    .spacing(8)
                    .align_x(Alignment::Center)
                    .width(Length::Fill);
                    ui.tile_button(
                        container(content)
                            .clip(true)
                            .padding([12, 4])
                            .align_x(Alignment::Center),
                        Some(launch),
                        false,
                        self.ring.is(i),
                    )
                    .width(96)
                    .into()
                };
                mouse_area(element).on_right_release(menu)
            };
            if self.all {
                for (i, id) in apps.iter().enumerate() {
                    body = body.push(entry(i, id));
                }
            } else {
                for (r, chunk) in apps.chunks(COLUMNS).enumerate() {
                    let mut line = row![].spacing(4);
                    for (c, id) in chunk.iter().enumerate() {
                        line = line.push(entry(r * COLUMNS + c, id));
                    }
                    body = body.push(line);
                }
                if !self.recent.is_empty() {
                    body = body.push(container(ui.heading("Recent files")).padding(Padding {
                        top: 14.0,
                        bottom: 4.0,
                        ..Padding::ZERO
                    }));
                }
                for (n, path) in self.recent.iter().enumerate() {
                    let name = path.file_name().unwrap_or_default().to_string_lossy();
                    let folder = path
                        .parent()
                        .and_then(|p| p.file_name())
                        .unwrap_or_default()
                        .to_string_lossy();
                    let content = row![
                        file_picture(search::file_icon(path, false), 24.0),
                        column![
                            text(name.into_owned()),
                            ui.muted(folder.into_owned()).size(13)
                        ]
                    ]
                    .spacing(12)
                    .align_y(Alignment::Center);
                    body = body.push(
                        ui.row_button(
                            content,
                            Some(Message::Do(Effect::OpenPath(path.clone()))),
                            false,
                            self.ring.is(apps.len() + n),
                        )
                        .height(44),
                    );
                }
            }
        }

        let user = std::env::var("USER").unwrap_or_else(|_| "user".into());
        let initial: String = user.chars().take(1).flat_map(char::to_uppercase).collect();
        let accent = ui.accent();
        let avatar = container(text(initial).color(ui.on_accent()).font(nexus_ui::bold()))
            .center(30)
            .style(move |_| container::Style {
                background: Some(accent.into()),
                border: iced::border::rounded(15),
                ..container::Style::default()
            });
        let mut power = row![
            row![avatar, ui.text(user)]
                .spacing(12)
                .align_y(Alignment::Center),
            Space::new().width(Length::Fill)
        ]
        .spacing(4)
        .align_y(Alignment::Center);
        let mut verbs = vec![
            (glyph::SIGN_OUT, Verb::SignOut),
            (glyph::SLEEP, Verb::Sleep),
            (glyph::RESTART, Verb::Restart),
            (glyph::POWER, Verb::ShutDown),
        ];
        if session::can_lock() {
            verbs.insert(0, (glyph::LOCK, Verb::Lock));
        }
        for (symbol, verb) in verbs {
            let button = ui.icon_button(
                ui.symbol(symbol, 20.0),
                Some(Message::Do(Effect::Session(verb))),
                false,
                false,
            );
            power = power.push(ui.tooltip(button, verb.label()));
        }

        let mut footer = column![].spacing(8);
        if data.update_waiting && crate::apps::in_path("nexus-update") {
            let mut choices = row![ui.text("An update is waiting"), Space::new().width(Length::Fill)]
                .spacing(8)
                .align_y(Alignment::Center);
            for (label, then) in [
                ("Update and restart", "--restart"),
                ("Update and shut down", "--shutdown"),
            ] {
                let run = Effect::Chain(vec![
                    Effect::Close,
                    Effect::Exec(vec!["nexus-update".into(), "apply".into(), then.into()]),
                ]);
                choices = choices.push(ui.button(
                    label,
                    nexus_ui::Kind::Plain,
                    Some(Message::Do(run)),
                    false,
                ));
            }
            footer = footer.push(choices);
        }
        footer = footer.push(power);
        let height = (room.height - 16.0).min(620.0);
        let content = column![
            container(field).padding(Padding {
                top: 18.0,
                left: 20.0,
                right: 20.0,
                bottom: 0.0
            }),
            ui.scroll(container(body).padding([14, 20]))
                .height(Length::Fill),
            ui.well(footer.padding([10, 14]), 0.0).width(Length::Fill),
        ];
        ui.panel(content, 16.0)
            .width(WIDTH.min(room.width - 20.0))
            .height(height)
            .into()
    }

    fn place(&self, data: &Data, _: Room) -> Place {
        if data.settings.taskbar.align == nexus_config::Align::Center {
            Place::bottom(Alignment::Center, 0.0)
        } else {
            Place::bottom(Alignment::Start, 10.0)
        }
    }

    fn key(&mut self, press: &Press, data: &Data) -> Vec<Effect> {
        let items = self.items(data);
        let columns = if self.query.is_empty() && !self.all {
            COLUMNS
        } else {
            1
        };
        let searching = !self.query.is_empty();
        if press.is(Named::Enter) {
            let at = self.ring.at.unwrap_or(0);
            return items.into_iter().nth(at).into_iter().collect();
        }
        let typing = press.is(Named::Space)
            || ((press.is(Named::ArrowLeft) || press.is(Named::ArrowRight))
                && (searching || self.ring.at.is_none()));
        if !typing && !press.is(Named::Home) && !press.is(Named::End) {
            self.ring
                .key(&press.key, press.modifiers, items.len(), columns);
        }
        Vec::new()
    }

    fn input(&mut self, input: Input, data: &Data) -> Vec<Effect> {
        let input = match input {
            Input::Early(t) => Input::Text(format!("{}{t}", self.query)),
            other => other,
        };
        match input {
            Input::Text(t) => {
                self.query = t;
                self.refresh(data);
                self.ring = if self.query.is_empty() {
                    Ring::default()
                } else {
                    Ring::first()
                };
            }
            Input::Tab(all) => {
                self.all = all == 1;
                self.ring = Ring::default();
            }
            _ => {}
        }
        Vec::new()
    }

    fn refresh(&mut self, data: &Data) {
        self.hits = data.search(&self.query);
        if std::env::var_os("NEXUS_DEBUG_SEARCH").is_some() {
            eprintln!("start {:?}: {} hits", self.query, self.hits.len());
        }
    }

    fn field(&self) -> Option<&'static str> {
        Some(FIELD)
    }
}

/// One result, as Start and Search list them.
pub fn hit_row<'a>(
    data: &'a Data,
    ui: Ui,
    hit: &'a Hit,
    selected: bool,
    filled: bool,
) -> Element<'a, Message> {
    let ink = if selected && filled {
        ui.on_accent()
    } else {
        ui.ink()
    };
    let picture: Element<'a, Message> = match &hit.picture {
        Picture::App(id) => data.icons.get(id).view(30.0, ui.alpha),
        Picture::Symbol(path) => container(glyph::line(path, 22.0, ink)).center(30).into(),
        Picture::File(id) => container(file_picture(*id, 28.0)).center(30).into(),
        Picture::Thumb(picture) => container(iced::widget::image(picture.clone()).width(30))
            .center(30)
            .into(),
    };
    let content = row![
        picture,
        container(text(hit.label.as_str()).wrapping(text::Wrapping::None))
            .width(Length::Fill)
            .clip(true),
        text(if hit.detail.is_empty() {
            hit.group
        } else {
            hit.detail.as_str()
        })
        .size(13)
        .wrapping(text::Wrapping::None),
    ]
    .spacing(12)
    .align_y(Alignment::Center);
    ui.row_button(
        content,
        Some(Message::Do(hit.effect.clone())),
        selected && filled,
        selected && !filled,
    )
    .height(44)
    .into()
}

/// The drawing for a kind of file.
pub fn file_picture<'a, M: 'a>(id: shell_core::icons::IconId, size: f32) -> iced::Element<'a, M> {
    iced::widget::svg(iced::widget::svg::Handle::from_memory(id.svg_bytes()))
        .width(size)
        .height(size)
        .into()
}
