//! How the window is laid out.

use crate::editview::EditMsg;
use crate::viewer::{self, Place, Scene};
use crate::{BOTTOM, Msg, Photos, SIDE, Screen, folder};
use iced::widget::{Space, column, container, row, stack, text};
use iced::{Alignment, Color, Element, Length};
use nexus_app::{Cx, Kind};
use nexus_ui::{Ui, glyph};

const HEART: &str = "M12 20C4 14 3 9 6 6.500c2-1.500 4.500-1 6 1.500 1.500-2.500 4-3 6-1.500 3 2.500 2 7.500-6 13.500z";
const MINUS: &str = "M5 12h14";
const PENCIL: &str = "M5 19l1-4 10-10 3 3-10 10zM14 7l3 3";

pub fn tool<'a>(
    ui: Ui,
    path: &'static str,
    label: &'a str,
    on: bool,
    message: Msg,
) -> Element<'a, Msg> {
    let b = ui.icon_button(glyph::line(path, 18.0, ui.ink()), Some(message), on, false);
    ui.tooltip(b, label)
}

fn sentence<'a>(ui: Ui, title: String, body: String) -> Element<'a, Msg> {
    container(
        column![ui.heading(title), ui.muted(body).size(13)]
            .spacing(8)
            .align_x(Alignment::Center),
    )
    .center(Length::Fill)
    .padding(24)
    .into()
}

/// `2026:12:24 18:30:00` as a person writes it.
pub fn date(exif: &str) -> Option<String> {
    let t = chrono::NaiveDateTime::parse_from_str(exif, "%Y:%m:%d %H:%M:%S").ok()?;
    Some(t.format("%-d %B %Y, %H:%M").to_string())
}

fn bytes(n: u64) -> String {
    match n {
        0..1000 => format!("{n} bytes"),
        1000..1_000_000 => format!("{:.0} kB", n as f64 / 1e3),
        _ => format!("{:.1} MB", n as f64 / 1e6),
    }
}

impl Photos {
    fn details<'a>(&'a self, ui: Ui) -> Element<'a, Msg> {
        let mut rows: Vec<(&'static str, String)> = Vec::new();
        let mut add = |label, value| rows.push((label, value));
        if let (Some(path), Some(p)) = (self.path(), &self.pic) {
            add("Name", folder::name(path));
            let meta = std::fs::metadata(path).ok();
            if let Some(m) = &meta {
                add("Size", bytes(m.len()));
            }
            add("Dimensions", format!("{} × {}", p.full.0, p.full.1));
            let taken = p.meta.taken.as_deref().and_then(date);
            match (taken, meta.and_then(|m| m.modified().ok())) {
                (Some(t), _) => add("Taken", t),
                (None, Some(m)) => {
                    let t: chrono::DateTime<chrono::Local> = m.into();
                    add("Changed", t.format("%-d %B %Y, %H:%M").to_string());
                }
                _ => {}
            }
            if let Some(c) = &p.meta.camera {
                add("Camera", c.clone());
            }
            if let Some(w) = &p.meta.place {
                add("Place", w.clone());
            }
            if let Some(dir) = path.parent() {
                add("Folder", dir.to_string_lossy().into_owned());
            }
        }
        let mut list = column![ui.heading("Information")].spacing(12);
        for (label, value) in rows {
            list = list.push(column![ui.muted(label).size(12), ui.text(value).size(13)].spacing(2));
        }
        container(ui.scroll(list.padding(14).width(Length::Fill)))
            .width(SIDE)
            .height(Length::Fill)
            .style(move |_| container::Style {
                background: Some(ui.panel_fill().into()),
                ..container::Style::default()
            })
            .into()
    }

    fn picture<'a>(&'a self, ui: Ui) -> Element<'a, Msg> {
        let empty: &[(u32, iced::advanced::image::Handle)] = &[];
        let place = self.place();
        let frames = self.pic.as_ref().map_or(empty, |p| &p.frames);
        let tile = self.tile.as_ref().map(|t| {
            let s = self.scale_now();
            let [x, y, w, h] = t.region;
            (
                &t.handle,
                Place {
                    x: place.x + x as f32 * s,
                    y: place.y + y as f32 * s,
                    w: w as f32 * s,
                    h: h as f32 * s,
                },
            )
        });
        let view = viewer::View {
            scene: Scene {
                frames,
                place,
                glide: self.glide,
                tile,
                crop: None,
                can_drag: place.w > self.view_size.width + 1.0
                    || place.h > self.view_size.height + 1.0,
                near: self.near,
            },
            on: Msg::Gesture,
        };
        // The wheel zooms and turns pages here, notch by notch.
        let mut layers = stack![nexus_ui::raw_wheel(view)];
        if let Some(e) = &self.error {
            let name = self.path().map(folder::name).unwrap_or_default();
            layers = layers.push(sentence(ui, name, e.clone()));
        }
        if self.near && self.list.len() > 1 {
            let arrow = |path, by| {
                let b = ui.icon_button(
                    glyph::line(path, 22.0, ui.ink()),
                    Some(Msg::Step(by)),
                    false,
                    false,
                );
                ui.panel(b, 20.0).padding(2)
            };
            layers = layers.push(
                container(row![
                    arrow(glyph::CHEVRON_LEFT, -1),
                    Space::new().width(Length::Fill),
                    arrow(glyph::CHEVRON_RIGHT, 1),
                ])
                .center_y(Length::Fill)
                .padding(10),
            );
        }
        if let Some((path, _)) = &self.undo {
            let bar = row![
                ui.text(format!("{} is in the trash", folder::name(path)))
                    .size(13),
                ui.button("Undo", Kind::Solid, Some(Msg::Undo), false),
            ]
            .spacing(14)
            .align_y(Alignment::Center);
            layers = layers.push(
                container(ui.panel(bar, 12.0).padding([8, 12]))
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .align_x(Alignment::Center)
                    .align_y(Alignment::End)
                    .padding(14),
            );
        }
        let area = container(layers).width(Length::Fill).height(Length::Fill);
        if self.full {
            area.style(|_| container::Style {
                background: Some(Color::BLACK.into()),
                ..container::Style::default()
            })
            .into()
        } else {
            area.into()
        }
    }

    fn bottom<'a>(&'a self, ui: Ui, width: f32) -> Element<'a, Msg> {
        let left = row![
            tool(
                ui,
                HEART,
                "Favourite (F)",
                self.is_favourite(),
                Msg::Favourite
            ),
            tool(ui, glyph::RESTART, "Turn (R)", false, Msg::Turn(1)),
            tool(ui, PENCIL, "Edit (E)", false, Msg::Edit(EditMsg::Start)),
            tool(
                ui,
                glyph::TRASH,
                "Move to trash (Delete)",
                false,
                Msg::Delete
            ),
        ]
        .spacing(2);
        let count = if self.list.is_empty() {
            String::new()
        } else {
            format!("{} of {}", self.at + 1, self.list.len())
        };
        let percent = format!("{:.0} %", self.scale_now() * self.scale * 100.0);
        let right = row![
            tool(ui, MINUS, "Zoom out (-)", false, Msg::Zoom(0.8)),
            ui.tooltip(
                ui.button(
                    percent,
                    Kind::Plain,
                    Some(if self.zoom.is_none() {
                        Msg::Actual
                    } else {
                        Msg::Fit
                    }),
                    false,
                )
                .width(92),
                "Fit (0) or full size (1)",
            ),
            tool(ui, glyph::PLUS, "Zoom in (+)", false, Msg::Zoom(1.25)),
            tool(ui, glyph::PLAY, "Slide show (F5)", self.show, Msg::Show),
        ]
        .spacing(2)
        .align_y(Alignment::Center);
        let middle = if width > 560.0 { count } else { String::new() };
        container(
            row![
                left,
                container(text(middle).size(13).color(ui.mute())).center_x(Length::Fill),
                right,
            ]
            .align_y(Alignment::Center),
        )
        .padding([0, 8])
        .center_y(BOTTOM)
        .into()
    }

    pub fn page<'a>(&'a self, cx: &'a Cx<Msg>) -> Element<'a, Msg> {
        let ui = cx.ui;
        if self.screen == Screen::Library {
            return self.library_page(cx);
        }
        if self.screen == Screen::Edit
            && let Some(e) = &self.editing
        {
            return self.edit_page(e, ui);
        }
        if self.path().is_none() {
            return sentence(
                ui,
                "No picture open".into(),
                "Open a picture from Files.".into(),
            );
        }
        if self.full {
            return self.picture(ui);
        }
        let mut middle = row![self.picture(ui)];
        if self.info {
            middle = middle.push(self.details(ui));
        }
        column![middle.height(Length::Fill), self.bottom(ui, cx.size.width)].into()
    }
}
