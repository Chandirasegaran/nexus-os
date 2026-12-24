//! Edit: crop, straighten, turn, light, contrast and warmth.

use crate::decode::{self, Ask};
use crate::edit::{self, Edit};
use crate::loader::beside;
use crate::viewer::{self, Place, Scene};
use crate::{Msg, Photos, SIDE, Screen, folder};
use iced::advanced::image::Handle;
use iced::widget::{Space, column, container, row, text};
use iced::{Alignment, Element, Length, Task};
use image::RgbaImage;
use nexus_app::{Cx, Kind};
use nexus_ui::{Ui, glyph};
use std::path::{Path, PathBuf};
use std::sync::Arc;

const TURN_LEFT: &str = "M5 12a7 7 0 1 0 2.500-5.400M7 3v4h4";

pub struct Editing {
    pub path: PathBuf,
    pub edit: Edit,
    /// The preview's pixels before any change.
    base: Arc<RgbaImage>,
    /// Those with everything but the crop done.
    frames: Vec<(u32, Handle)>,
    pub size: (u32, u32),
    pub busy: bool,
}

#[derive(Debug, Clone)]
pub enum EditMsg {
    Start,
    Base(PathBuf, u8, Result<Arc<RgbaImage>, String>),
    Turn(u8),
    Straight(u32),
    Light(u32),
    Contrast(u32),
    Warmth(u32),
    Crop([f32; 4]),
    Reset,
    Cancel,
    Save,
    SaveCopy,
    Saved(Result<(PathBuf, &'static str), String>),
}

impl Editing {
    fn redraw(&mut self) {
        let out = edit::before_crop((*self.base).clone(), &self.edit);
        self.size = out.dimensions();
        self.frames = vec![(
            0,
            Handle::from_rgba(self.size.0, self.size.1, out.into_raw()),
        )];
    }
}

/// The ending a picture can be written back with.
fn writable(path: &Path) -> Option<String> {
    let e = path.extension()?.to_str()?;
    matches!(
        e.to_ascii_lowercase().as_str(),
        "png" | "jpg" | "jpeg" | "webp" | "bmp" | "tif" | "tiff"
    )
    .then(|| e.to_owned())
}

/// `beach (edited).jpg`, numbered if that is taken.
fn copy_name(path: &Path) -> PathBuf {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let ending = writable(path).unwrap_or_else(|| "png".into());
    (1..)
        .map(|n| {
            let n = if n == 1 {
                String::new()
            } else {
                format!(" {n}")
            };
            path.with_file_name(format!("{stem} (edited{n}).{ending}"))
        })
        .find(|p| p.symlink_metadata().is_err())
        .unwrap_or_default()
}

fn trash(path: &Path) -> bool {
    let (tx, rx) = std::sync::mpsc::channel();
    let _job = nexus_fs::start(
        nexus_fs::Env::from_system(),
        nexus_fs::Op::Trash(vec![path.to_owned()]),
        move |event| match event {
            nexus_fs::Event::Ask(_, reply) => {
                let _ = reply.send(nexus_fs::Answer::Cancel);
            }
            nexus_fs::Event::Done(report) => {
                let _ = tx.send(report);
            }
            _ => {}
        },
    );
    rx.recv()
        .is_ok_and(|r| !r.record.is_empty() && r.errors.is_empty())
}

/// Write the edited picture in the original's place; the original goes to
/// the trash.
fn replace(path: &Path, e: &Edit) -> Result<(), String> {
    let ending = writable(path).ok_or("This kind can only be saved as a copy.")?;
    let name = folder::name(path);
    let part = path.with_file_name(format!(".{name}.edited.{ending}"));
    decode::render(path, &part, e)?;
    if !trash(path) {
        let _ = std::fs::remove_file(&part);
        return Err("The original could not go to the trash, so nothing changed.".into());
    }
    std::fs::rename(&part, path).map_err(|e| format!("Could not save: {e}"))
}

impl Photos {
    pub fn edit_update(&mut self, msg: EditMsg, cx: &mut Cx<Msg>) -> Task<Msg> {
        if let EditMsg::Start = msg {
            let (Some(path), Some(_)) = (self.path().map(Path::to_owned), &self.pic) else {
                return Task::none();
            };
            self.show = false;
            let turn = self.turn;
            let fit = (
                (self.view_size.width * self.scale).max(64.0) as u32,
                (self.view_size.height * self.scale).max(64.0) as u32,
            );
            let p = path.clone();
            return beside(move || {
                let ask = Ask {
                    fit,
                    region: None,
                    turn: 0,
                };
                let shot = decode::load(&p, &ask)?;
                let (w, h) = shot.size;
                let pixels = shot.frames.into_iter().next().map(|f| f.1);
                pixels
                    .and_then(|px| RgbaImage::from_raw(w, h, px))
                    .map(Arc::new)
                    .ok_or_else(|| "This picture cannot be edited.".to_owned())
            })
            .map(move |r| {
                let r = r.unwrap_or_else(|| Err("This picture cannot be edited.".into()));
                Msg::Edit(EditMsg::Base(path.clone(), turn, r))
            });
        }
        let msg = match msg {
            EditMsg::Base(path, turn, Ok(base)) => {
                if self.path() == Some(&path) {
                    let size = base.dimensions();
                    let mut e = Editing {
                        path,
                        edit: Edit {
                            turn,
                            ..Edit::default()
                        },
                        base,
                        frames: Vec::new(),
                        size,
                        busy: false,
                    };
                    e.redraw();
                    self.editing = Some(e);
                    self.screen = Screen::Edit;
                    self.glide = None;
                }
                return Task::none();
            }
            EditMsg::Base(_, _, Err(e)) => {
                cx.toast(e);
                return Task::none();
            }
            other => other,
        };
        let Some(e) = &mut self.editing else {
            return Task::none();
        };
        let tenth = |v: u32| (v as f32 - 150.0) / 10.0;
        let level = |v: u32| v as f32 - 100.0;
        match msg {
            EditMsg::Turn(by) => {
                e.edit.turn = (e.edit.turn + by) % 4;
                e.edit.crop = Edit::default().crop;
                e.redraw();
            }
            EditMsg::Straight(v) => {
                e.edit.straight = tenth(v);
                e.redraw();
            }
            EditMsg::Light(v) => {
                e.edit.light = level(v);
                e.redraw();
            }
            EditMsg::Contrast(v) => {
                e.edit.contrast = level(v);
                e.redraw();
            }
            EditMsg::Warmth(v) => {
                e.edit.warmth = level(v);
                e.redraw();
            }
            EditMsg::Crop(c) => e.edit.crop = c,
            EditMsg::Reset => {
                e.edit = Edit::default();
                e.redraw();
            }
            EditMsg::Cancel => {
                self.editing = None;
                self.screen = Screen::View;
            }
            EditMsg::Save | EditMsg::SaveCopy if e.busy => {}
            EditMsg::Save => {
                e.busy = true;
                let (path, edit) = (e.path.clone(), e.edit);
                return beside(move || {
                    replace(&path, &edit).map(|()| (path, "Saved. The original is in the trash."))
                })
                .map(saved);
            }
            EditMsg::SaveCopy => {
                e.busy = true;
                let (path, edit) = (e.path.clone(), e.edit);
                return beside(move || {
                    let out = copy_name(&path);
                    decode::render(&path, &out, &edit).map(|()| (out, "Saved a copy"))
                })
                .map(saved);
            }
            EditMsg::Saved(Ok((path, words))) => {
                self.editing = None;
                self.screen = Screen::View;
                self.cache.forget(&path);
                cx.toast(words);
                return self.open(path, cx);
            }
            EditMsg::Saved(Err(words)) => {
                e.busy = false;
                cx.toast(words);
            }
            EditMsg::Start | EditMsg::Base(..) => {}
        }
        Task::none()
    }

    pub fn edit_page<'a>(&'a self, e: &'a Editing, ui: Ui) -> Element<'a, Msg> {
        let room = (
            (self.view_size.width - 32.0).max(32.0),
            (self.view_size.height - 32.0).max(32.0),
        );
        let k = (room.0 / e.size.0 as f32).min(room.1 / e.size.1 as f32);
        let view = viewer::View {
            scene: Scene {
                frames: &e.frames,
                place: Place::centred(0.0, 0.0, e.size.0 as f32 * k, e.size.1 as f32 * k),
                glide: None,
                tile: None,
                crop: Some(e.edit.crop),
                can_drag: false,
                near: false,
            },
            on: Msg::Gesture,
        };
        let slide = |label: &'static str,
                     shown: String,
                     range: std::ops::RangeInclusive<u32>,
                     value: u32,
                     change: fn(u32) -> EditMsg| {
            column![
                row![
                    ui.text(label).size(13).width(Length::Fill),
                    ui.muted(shown).size(12)
                ],
                ui.slider(range, value, move |v| Msg::Edit(change(v))),
            ]
            .spacing(2)
        };
        let level = |label, v: f32, change| {
            slide(
                label,
                format!("{v:+.0}"),
                0..=200,
                (v + 100.0).round() as u32,
                change,
            )
        };
        let turn = |path, label, by| {
            crate::view::tool(ui, path, label, false, Msg::Edit(EditMsg::Turn(by)))
        };
        let panel = column![
            row![
                ui.heading("Edit").width(Length::Fill),
                turn(TURN_LEFT, "Turn left", 3),
                turn(glyph::RESTART, "Turn right", 1),
            ]
            .align_y(Alignment::Center),
            ui.muted("Drag the frame to crop.").size(12),
            slide(
                "Straighten",
                format!("{:+.1}°", e.edit.straight),
                0..=300,
                (e.edit.straight * 10.0 + 150.0).round() as u32,
                EditMsg::Straight
            ),
            level("Light", e.edit.light, EditMsg::Light),
            level("Contrast", e.edit.contrast, EditMsg::Contrast),
            level("Warmth", e.edit.warmth, EditMsg::Warmth),
            ui.button("Reset", Kind::Plain, Some(Msg::Edit(EditMsg::Reset)), false),
        ]
        .spacing(12);
        let mut ends = column![
            ui.button(
                "Save a copy",
                Kind::Solid,
                Some(Msg::Edit(EditMsg::SaveCopy)),
                false
            )
            .width(Length::Fill)
        ]
        .spacing(6);
        if writable(&e.path).is_some() {
            ends = ends.push(
                ui.button("Save", Kind::Plain, Some(Msg::Edit(EditMsg::Save)), false)
                    .width(Length::Fill),
            );
        }
        ends = ends.push(
            ui.button(
                "Cancel",
                Kind::Plain,
                Some(Msg::Edit(EditMsg::Cancel)),
                false,
            )
            .width(Length::Fill),
        );
        if e.busy {
            ends = ends.push(container(text("Saving…").size(12)).center_x(Length::Fill));
        }
        let side = column![
            ui.scroll(container(panel).padding(14)).height(Length::Fill),
            container(ends).padding(14),
            Space::new().height(0),
        ];
        let fill = ui.panel_fill();
        row![
            container(view).width(Length::Fill).height(Length::Fill),
            container(side)
                .width(SIDE)
                .height(Length::Fill)
                .style(move |_| container::Style {
                    background: Some(fill.into()),
                    ..container::Style::default()
                }),
        ]
        .into()
    }
}

fn saved(r: Option<Result<(PathBuf, &'static str), String>>) -> Msg {
    Msg::Edit(EditMsg::Saved(
        r.unwrap_or_else(|| Err("Saving failed.".into())),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_kinds() {
        assert_eq!(writable(Path::new("a.JPG")).as_deref(), Some("JPG"));
        assert_eq!(writable(Path::new("a.gif")), None);
        assert_eq!(
            copy_name(Path::new("/nowhere/a.svg")),
            Path::new("/nowhere/a (edited).png")
        );
    }
}
