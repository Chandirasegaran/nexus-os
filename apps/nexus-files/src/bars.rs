//! Everything around the list: tabs, path bar, tool bar, side bar, details,
//! the work in progress and the status line.

use crate::app::{Files, Msg, PATH_ID, RENAME_ID, SEARCH_ID, shared};
use crate::fileview::{FileView, layout_columns};
use crate::geometry::{Mode, PAD};
use crate::sidebar::SideBar;
use crate::tab::Place;
use crate::{draw, types};
use iced::widget::{
    Space, column, container, mouse_area, pin, progress_bar, row, stack, text, text_input,
};
use iced::{Alignment, Color, Element, Length, Point};
use nexus_app::Cx;
use nexus_ui::{Kind, Ui, glyph};
use std::path::PathBuf;

const CUT: &str = "M6 16a3 3 0 1 0 .01 0zM18 16a3 3 0 1 0 .01 0zM8 17L18 4M16 17L6 4";
const COPY: &str = "M9 9h11v11H9zM5 15H4V4h11v1";
const PASTE: &str = "M8 5H6v15h12V5h-2M9 3h6v4H9z";
const RENAME: &str = "M4 8h8M4 16h8M16 4v16M13 4h6M13 20h6";
const MORE: &str = "M5 12h2M11 12h2M17 12h2";
const UP: &str = "M12 19V5M6 11l6-6 6 6";
const INFO: &str = "M4 5h16v14H4zM15 5v14";
const RELOAD: &str = "M19 12a7 7 0 1 1-2.500-5.400M17 3v4h-4";

/// Where the first tab starts on the title line.
const TABS_X: f32 = 40.0;
/// Room for the new-tab button, a place to drag the window and its buttons.
const TABS_END: f32 = 190.0;

fn tab_width(count: usize, window: f32) -> f32 {
    ((window - TABS_X - TABS_END) / count.max(1) as f32 - 2.0).clamp(34.0, 190.0)
}

pub fn tab_at(count: usize, window: f32, p: Point) -> Option<usize> {
    if p.y >= nexus_app::BAR || p.x < TABS_X {
        return None;
    }
    let i = ((p.x - TABS_X) / (tab_width(count, window) + 2.0)) as usize;
    (i < count).then_some(i)
}

fn small<'a>(ui: Ui, path: &'static str, message: Option<Msg>) -> iced::widget::Button<'a, Msg> {
    let ink = if message.is_some() {
        ui.ink()
    } else {
        ui.mute().scale_alpha(0.6)
    };
    ui.icon_button(glyph::line(path, 16.0, ink), message, false, false)
        .width(30)
        .height(30)
}

pub fn tabs<'a>(f: &'a Files, cx: &'a Cx<Msg>) -> Element<'a, Msg> {
    let ui = cx.ui;
    let width = tab_width(f.tabs.len(), cx.size.width);
    let mut line = row![].spacing(2).align_y(Alignment::Center);
    for (i, t) in f.tabs.iter().enumerate() {
        let on = i == f.active;
        let ink = if on { ui.ink() } else { ui.mute() };
        let title = t.place.title(&f.env.home);
        let room = width - if width > 70.0 { 44.0 } else { 14.0 };
        let mut inside = row![
            container(
                text(draw::fitted(&title, 13.0, room.max(10.0), 1))
                    .size(13)
                    .color(ink)
                    .wrapping(text::Wrapping::None)
            )
            .width(Length::Fill)
            .clip(true)
        ]
        .align_y(Alignment::Center);
        if width > 70.0 {
            inside = inside.push(
                ui.icon_button(
                    glyph::line(glyph::CLOSE, 12.0, ink),
                    Some(Msg::CloseTab(i)),
                    false,
                    false,
                )
                .width(22)
                .height(22),
            );
        }
        let drop = f
            .drop_on
            .as_ref()
            .is_some_and(|d| d.spot == crate::dnd::Spot::Tab(i));
        let fill = if on { ui.line() } else { Color::TRANSPARENT };
        let edge = if drop {
            ui.accent()
        } else {
            Color::TRANSPARENT
        };
        let pill = container(inside)
            .width(width)
            .height(30)
            .padding(iced::Padding::ZERO.left(10).right(4))
            .center_y(30)
            .style(move |_| container::Style {
                background: Some(fill.into()),
                border: iced::Border {
                    color: edge,
                    width: 2.0,
                    radius: 8.0.into(),
                },
                ..container::Style::default()
            });
        line = line.push(
            mouse_area(pill)
                .on_press(Msg::TabPress(i))
                .on_enter(Msg::TabEnter(i))
                .on_release(Msg::TabRelease)
                .on_right_press(Msg::TabMenu(i))
                .on_middle_press(Msg::CloseTab(i)),
        );
    }
    line = line.push(small(ui, glyph::PLUS, Some(Msg::NewTab(None))));
    line.into()
}

/// The folders from the start of the path to here.
fn crumbs(f: &Files) -> Vec<(String, Place)> {
    match &f.tab().place {
        Place::Folder(dir) => {
            let home = &f.env.home;
            let (mut at, name, rest) = match dir.strip_prefix(home) {
                Ok(rest) => (home.clone(), "Home", rest),
                Err(_) => (
                    PathBuf::from("/"),
                    "System",
                    dir.strip_prefix("/").unwrap_or(dir),
                ),
            };
            let mut out = vec![(name.to_owned(), Place::Folder(at.clone()))];
            for part in rest.iter() {
                at.push(part);
                out.push((nexus_fs::name::shown(part), Place::Folder(at.clone())));
            }
            out
        }
        place => vec![(place.title(&f.env.home), place.clone())],
    }
}

fn path_bar<'a>(f: &'a Files, cx: &'a Cx<Msg>) -> Element<'a, Msg> {
    let ui = cx.ui;
    let t = f.tab();
    let width = cx.size.width;
    let back = (!t.back.is_empty()).then_some(Msg::Back);
    let forward = (!t.forward.is_empty()).then_some(Msg::Forward);
    let up = f
        .folder()
        .is_some_and(|d| d.parent().is_some())
        .then_some(Msg::Up);
    let search_width = (width * 0.26).clamp(110.0, 240.0);
    let filtering = !f.search_text.is_empty();
    let path: Element<'a, Msg> = match &f.path_text {
        Some(typed) => text_input("Folder or address", typed)
            .id(PATH_ID)
            .on_input(Msg::PathTyped)
            .padding([5, 10])
            .size(13)
            .style(ui.field_style(8.0, false))
            .into(),
        None => {
            let room =
                (width - search_width - 150.0 - if filtering { 64.0 } else { 0.0 }).max(60.0);
            let all = crumbs(f);
            // The nearest folders matter most: drop from the far end.
            let mut used = 0.0;
            let mut from = all.len();
            for (i, (name, _)) in all.iter().enumerate().rev() {
                let w = draw::measure(name, 13.0, 4000.0).width + 30.0;
                if used + w > room && i + 1 < all.len() {
                    break;
                }
                used += w;
                from = i;
            }
            let mut line = row![].align_y(Alignment::Center);
            if from > 0 {
                line = line.push(text("\u{2026} ").size(13).color(ui.mute()));
            }
            let last = all.len() - 1;
            for (i, (name, place)) in all.into_iter().enumerate().skip(from) {
                if i > from {
                    line = line.push(glyph::line(glyph::CHEVRON_RIGHT, 12.0, ui.mute()));
                }
                let label = draw::fitted(&name, 13.0, (room - 30.0).max(30.0), 1);
                line = line.push(
                    ui.tile_button(
                        container(text(label).size(13).color(if i == last {
                            ui.ink()
                        } else {
                            ui.mute()
                        }))
                        .center_y(Length::Fill)
                        .padding([0, 6]),
                        Some(Msg::Go(place)),
                        false,
                        false,
                    )
                    .height(24),
                );
            }
            let well = ui
                .well(line, 8.0)
                .padding([3, 6])
                .width(Length::Fill)
                .height(30);
            mouse_area(well.clip(true)).on_press(Msg::EditPath).into()
        }
    };
    let search = text_input("Search", &f.search_text)
        .id(SEARCH_ID)
        .on_input(Msg::Search)
        .padding([5, 10])
        .size(13)
        .width(search_width)
        .style(ui.field_style(8.0, false));
    let mut bar = row![
        small(ui, glyph::CHEVRON_LEFT, back),
        small(ui, glyph::CHEVRON_RIGHT, forward),
        small(ui, UP, up),
        small(ui, RELOAD, Some(Msg::Reload)),
        path,
        search,
    ]
    .spacing(4)
    .align_y(Alignment::Center);
    if filtering {
        bar = bar.push(ui.tooltip(small(ui, glyph::SLIDERS, Some(Msg::FilterMenu)), "Filters"));
        bar = bar.push(
            ui.tooltip(
                ui.icon_button(
                    glyph::line(glyph::TEXT, 16.0, ui.ink()),
                    Some(Msg::SearchContents),
                    f.search_contents,
                    false,
                )
                .width(30)
                .height(30),
                "Look inside files too",
            ),
        );
    }
    container(bar).padding([4, 8]).into()
}

fn tool_bar<'a>(f: &'a Files, cx: &'a Cx<Msg>) -> Element<'a, Msg> {
    let ui = cx.ui;
    let t = f.tab();
    let folder = matches!(t.place, Place::Folder(_));
    let chosen = !t.selected.is_empty();
    let trash = t.place == Place::Trash;
    let narrow = cx.size.width < 620.0;
    let tip = |path, message: Option<Msg>, label: &'static str| {
        ui.tooltip(small(ui, path, message), label)
    };
    let word = |label: &'static str, message: Msg| {
        ui.button(label, Kind::Plain, Some(message), false)
            .height(30)
    };
    let mut bar = row![].spacing(4).align_y(Alignment::Center);
    if folder {
        bar = bar.push(
            ui.button("New", Kind::Solid, Some(Msg::NewMenu), false)
                .height(30),
        );
    }
    let some = |m: Msg| chosen.then_some(m);
    if trash {
        bar = bar.push(word("Empty trash", Msg::EmptyTrash));
        if chosen {
            bar = bar.push(word("Restore", Msg::Restore));
        }
        bar = bar.push(tip(glyph::TRASH, some(Msg::Delete), "Delete for ever"));
    } else {
        bar = bar
            .push(tip(CUT, some(Msg::Cut), "Cut"))
            .push(tip(COPY, some(Msg::Copy), "Copy"))
            .push(tip(PASTE, folder.then_some(Msg::Paste), "Paste"))
            .push(tip(RENAME, some(Msg::Rename), "Rename"))
            .push(tip(glyph::TRASH, some(Msg::Delete), "Move to trash"));
    }
    bar = bar.push(Space::new().width(Length::Fill));
    let extract = folder
        && t.chosen()
            .any(|i| !i.entry.is_dir() && nexus_fs::archive::can_extract(&i.entry.name));
    if extract {
        bar = bar.push(word("Extract", Msg::Extract));
    }
    if narrow {
        bar = bar.push(tip(glyph::OVERVIEW, Some(Msg::ViewMenu), "View"));
    } else {
        bar = bar
            .push(word("Sort", Msg::SortMenu))
            .push(word("View", Msg::ViewMenu));
    }
    bar = bar.push(tip(MORE, Some(Msg::MoreMenu), "More")).push(
        ui.tooltip(
            ui.icon_button(
                glyph::line(INFO, 16.0, ui.ink()),
                Some(Msg::ToggleDetails),
                f.prefs.details,
                false,
            )
            .width(30)
            .height(30),
            "Details",
        ),
    );
    container(bar)
        .padding(iced::Padding::from([0, 8]).bottom(6))
        .into()
}

fn view<'a>(f: &'a Files, cx: &'a Cx<Msg>) -> Element<'a, Msg> {
    let ui = cx.ui;
    let t = f.tab();
    let renaming = f
        .renaming
        .as_ref()
        .and_then(|r| (0..t.len()).find(|&i| t.item(i).is_some_and(|x| x.path == r.0)));
    let empty = if let Some(e) = &t.error {
        e.as_str()
    } else if t.loading {
        "Reading\u{2026}"
    } else {
        match t.place {
            Place::Trash => "The trash is empty",
            Place::Recent => "No recent files",
            Place::Computer => "",
            Place::Search { .. } => "Nothing found",
            Place::Folder(_) => "This folder is empty",
        }
    };
    let drop = match f.drop_on.as_ref().map(|d| &d.spot) {
        Some(crate::dnd::Spot::Item(i)) => Some(*i),
        _ => None,
    };
    let list = FileView {
        ui,
        tab: t,
        zoom: f.prefs.zoom,
        columns: &f.prefs.columns,
        cut: cut_set(),
        thumbs: &f.thumbs,
        renaming,
        drop,
        empty,
        on: Box::new(Msg::View),
    };
    let mut layers = stack![Element::from(list)]
        .width(Length::Fill)
        .height(Length::Fill);
    if let (Some(i), Some((_, name))) = (renaming, &f.renaming) {
        let geo = f.geometry();
        let r = geo.rect(i);
        let mode = t.looks.mode;
        let (icon, _) = mode.cell(f.prefs.zoom);
        let head = f.view_at.height - f.view_height();
        let y = r.y - t.scroll + head;
        let (x, y, w) = match mode {
            Mode::Large | Mode::Medium => (r.x + 2.0, y + icon + 8.0, r.width - 4.0),
            Mode::Small | Mode::List => (
                r.x + icon + 12.0,
                y + (r.height - 26.0) / 2.0,
                r.width - icon - 16.0,
            ),
            Mode::Tiles => (r.x + icon + 12.0, y + 2.0, r.width - icon - 16.0),
            Mode::Details => {
                let name_width = layout_columns(&f.prefs.columns, f.view_at.width)
                    .first()
                    .map_or(200.0, |c| c.2);
                (
                    PAD + icon + 10.0,
                    y + (r.height - 26.0) / 2.0,
                    name_width - icon - 16.0,
                )
            }
        };
        if y > head - 10.0 && y < f.view_at.height {
            let field = text_input("Name", name)
                .id(RENAME_ID)
                .on_input(Msg::RenameTyped)
                .padding([4, 6])
                .size(13)
                .width(w.max(80.0))
                .style(ui.field_style(6.0, false));
            layers = layers.push(pin(field).x(x).y(y));
        }
    }
    cx.arrive(layers)
}

/// The faded names: a copy that lives as long as the program, refreshed when
/// it changes, so that drawing borrows without holding the lock.
fn cut_set() -> &'static std::collections::HashSet<PathBuf> {
    use std::sync::OnceLock;
    static EMPTY: OnceLock<std::collections::HashSet<PathBuf>> = OnceLock::new();
    type Set = std::collections::HashSet<PathBuf>;
    thread_local! {
        static LAST: std::cell::Cell<&'static Set> = std::cell::Cell::new(
            EMPTY.get_or_init(Set::new),
        );
    }
    let now = &shared().cut;
    LAST.with(|last| {
        if last.get() != now {
            // Cuts are rare, by hand: what is leaked stays tiny.
            last.set(Box::leak(Box::new(now.clone())));
        }
        last.get()
    })
}

fn details<'a>(f: &'a Files, cx: &'a Cx<Msg>) -> Element<'a, Msg> {
    let ui = cx.ui;
    let t = f.tab();
    let mut col = column![].spacing(6).align_x(Alignment::Center);
    let fact = |k: &'static str, v: String| {
        row![
            text(k).size(12).color(ui.mute()).width(64),
            text(v).size(12).wrapping(text::Wrapping::Glyph),
        ]
        .spacing(8)
        .width(Length::Fill)
    };
    let chosen: Vec<_> = t.chosen().take(1000).collect();
    let name = |s: String| {
        text(s)
            .size(14)
            .width(Length::Fill)
            .align_x(Alignment::Center)
            .wrapping(text::Wrapping::Glyph)
    };
    match chosen.as_slice() {
        [one] => {
            let (mut words, mut icon) = types::of(&one.entry);
            if one.entry.is_dir() {
                icon = types::folder(&one.path);
            } else if let Some(k) = f.thumbs.kind(&one.path, one.entry.mtime) {
                (words, icon) = (k.words.clone(), k.icon);
            }
            let picture: Element<'a, Msg> = match f.thumbs.get(&one.path, one.entry.mtime) {
                Some((h, _)) => iced::widget::image(h.clone())
                    .width(Length::Fill)
                    .height(150)
                    .into(),
                None => nexus_ui::icons::Picture::themed(icon, ui.dark).view(96.0, 1.0),
            };
            col = col.push(picture).push(name(one.shown()));
            col = col.push(Space::new().height(6));
            col = col.push(fact("Type", words));
            if !one.entry.is_dir() {
                col = col.push(fact("Size", types::size(one.entry.size)));
            }
            col = col.push(fact("Modified", types::date(one.entry.mtime)));
            if !one.note.is_empty() {
                col = col.push(fact("Where", one.note.clone()));
            }
        }
        [] => {
            col = col
                .push(name(t.place.title(&f.env.home)))
                .push(text(items(t.len())).size(12).color(ui.mute()));
        }
        many => {
            let bytes = many
                .iter()
                .filter(|i| !i.entry.is_dir())
                .map(|i| i.entry.size)
                .sum();
            col = col
                .push(name(format!("{} selected", items(t.selected.len()))))
                .push(text(types::size(bytes)).size(12).color(ui.mute()));
        }
    }
    container(ui.scroll(container(col).padding([12, 12])))
        .width(230)
        .height(Length::Fill)
        .into()
}

fn items(n: usize) -> String {
    if n == 1 {
        "1 item".into()
    } else {
        format!("{n} items")
    }
}

fn work<'a>(f: &'a Files, ui: Ui) -> Option<Element<'a, Msg>> {
    let shown: Vec<_> = f.jobs.iter().filter(|j| j.shown).collect();
    if shown.is_empty() {
        return None;
    }
    let mut all = column![].spacing(6);
    for j in shown {
        let p = &j.progress;
        let part = if p.bytes > 0 {
            p.bytes_done as f32 / p.bytes as f32
        } else if p.files > 0 {
            p.files_done as f32 / p.files as f32
        } else {
            0.0
        };
        let paused = j.ctl.paused();
        let state = if paused {
            "Paused".to_owned()
        } else if j.waiting {
            "Waiting".to_owned()
        } else {
            let mut s = format!("{} of {}", types::size(p.bytes_done), types::size(p.bytes));
            if let Some((rate, left)) = j.speed() {
                let left = match left {
                    0..60 => format!("{left} s"),
                    60..3600 => format!("{} min", left / 60),
                    _ => format!("{} h", left / 3600),
                };
                s.push_str(&format!(", {}/s, {left} left", types::size(rate)));
            }
            s
        };
        let words = column![
            text(j.label.clone())
                .size(13)
                .wrapping(text::Wrapping::None),
            progress_bar(0.0..=1.0, part).girth(5).style(move |_| {
                progress_bar::Style {
                    background: ui.line().into(),
                    bar: ui.accent().into(),
                    border: iced::Border {
                        radius: 3.0.into(),
                        ..iced::Border::default()
                    },
                }
            }),
            text(state).size(11).color(ui.mute()),
        ]
        .spacing(3);
        all = all.push(
            row![
                container(words).width(Length::Fill).clip(true),
                ui.button(
                    if paused { "Resume" } else { "Pause" },
                    Kind::Plain,
                    Some(Msg::Pause(j.id)),
                    false
                )
                .height(30),
                ui.button("Cancel", Kind::Plain, Some(Msg::Cancel(j.id)), false)
                    .height(30),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        );
    }
    Some(container(all).padding([8, 12]).width(Length::Fill).into())
}

fn status<'a>(f: &'a Files, cx: &'a Cx<Msg>) -> Element<'a, Msg> {
    let ui = cx.ui;
    let t = f.tab();
    let mut words = if t.loading {
        format!("Reading\u{2026} {}", items(t.len()))
    } else {
        items(t.len())
    };
    if !t.selected.is_empty() {
        let bytes: u64 = t
            .chosen()
            .filter(|i| !i.entry.is_dir())
            .map(|i| i.entry.size)
            .sum();
        words.push_str(&format!("    {} selected", t.selected.len()));
        if bytes > 0 {
            words.push_str(&format!(", {}", types::size(bytes)));
        }
    }
    let zoom = ui
        .slider(70..=180, (f.prefs.zoom * 100.0).round() as u32, |z| {
            Msg::Zoom(z as f32 / 100.0)
        })
        .on_release(Msg::ZoomDone)
        .width(96)
        .height(20);
    container(
        row![
            text(words).size(12).color(ui.mute()),
            Space::new().width(Length::Fill),
            zoom,
        ]
        .align_y(Alignment::Center),
    )
    .padding([2, 12])
    .height(26)
    .into()
}

pub fn window<'a>(f: &'a Files, cx: &'a Cx<Msg>) -> Element<'a, Msg> {
    let ui = cx.ui;
    let width = cx.size.width;
    let mut body = row![];
    if width >= 560.0 {
        let selected = f
            .rows
            .iter()
            .position(|r| r.place.as_ref() == Some(&f.tab().place));
        let drop = match f.drop_on.as_ref().map(|d| &d.spot) {
            Some(crate::dnd::Spot::Side(i)) => Some(*i),
            _ => None,
        };
        let side = SideBar {
            ui,
            rows: &f.rows,
            selected,
            drop,
        };
        body = body.push(container(Element::from(side)).width(190));
        body = body.push(
            container(Space::new())
                .width(1)
                .height(Length::Fill)
                .style(move |_| container::Style {
                    background: Some(ui.line().into()),
                    ..container::Style::default()
                }),
        );
    }
    body = body.push(if f.tab().place == Place::Computer {
        crate::computer::view(f, ui)
    } else {
        view(f, cx)
    });
    if f.prefs.details && width >= 760.0 {
        body = body.push(details(f, cx));
    }
    let rule = || ui.rule();
    let mut all = column![
        path_bar(f, cx),
        tool_bar(f, cx),
        rule(),
        body.height(Length::Fill)
    ];
    if let Some(w) = work(f, ui) {
        all = all.push(rule()).push(w);
    }
    all.push(rule()).push(status(f, cx)).into()
}
