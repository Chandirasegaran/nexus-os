//! The four views.

use crate::{Calendar, HOUR, Msg, View, grid_id, quick_id};
use chrono::{Datelike, Days, NaiveDate, Timelike};
use iced::{
    Alignment, Color, Element, Length, Padding,
    mouse::ScrollDelta,
    widget::{Space, column, container, mouse_area, row, text},
};
use nexus_agenda::store::{COLOURS, Item};
use nexus_app::{Cx, Kind, Ui};
use nexus_ui::glyph;

const HOURS: f32 = 46.0;
const WEEKS: f32 = 28.0;
const CHIP: f32 = 17.0;

pub fn rgb(c: u32) -> Color {
    Color::from_rgb8((c >> 16) as u8, (c >> 8) as u8, c as u8)
}

fn colour(name: &str) -> Color {
    rgb(COLOURS.iter().find(|c| c.0 == name).unwrap_or(&COLOURS[0]).1)
}

/// Words that fit in about `width` pixels of small text.
fn fit(words: &str, width: f32) -> String {
    let room = ((width / 6.8) as usize).max(3);
    if words.chars().count() <= room {
        return words.to_owned();
    }
    let cut: String = words.chars().take(room - 1).collect();
    format!("{}…", cut.trim_end())
}

fn add(d: NaiveDate, n: u64) -> NaiveDate {
    d.checked_add_days(Days::new(n)).unwrap_or(d)
}

impl Calendar {
    fn clock(&self, item: &Item) -> String {
        let t = item.at.start.with_timezone(&self.local);
        t.format(if self.h24 { "%H:%M" } else { "%-I:%M" }).to_string()
    }

    fn heading(&self) -> String {
        let day = self.day;
        match self.view {
            View::Month => day.format("%B %Y").to_string(),
            View::Week => {
                let (a, b) = self.span();
                if a.month() == b.month() {
                    format!("{}–{}", a.day(), b.format("%-d %B %Y"))
                } else {
                    format!("{} – {}", a.format("%-d %b"), b.format("%-d %b %Y"))
                }
            }
            View::Day => day.format("%A %-d %B %Y").to_string(),
            View::List => format!("From {}", day.format("%-d %B %Y")),
        }
    }

    pub fn page<'a>(&'a self, cx: &'a Cx<Msg>) -> Element<'a, Msg> {
        let ui = cx.ui;
        let arrow = |path, by| {
            ui.icon_button(ui.symbol(path, 18.0), Some(Msg::Step(by)), false, false)
                .width(30)
                .height(30)
        };
        let narrow = cx.size.width < 620.0;
        let mut top = row![
            arrow(glyph::CHEVRON_LEFT, -1),
            arrow(glyph::CHEVRON_RIGHT, 1),
            ui.button("Today", Kind::Raised, Some(Msg::Today), false).height(30),
            container(ui.heading(self.heading())).padding([0, 8]),
            Space::new().width(Length::Fill),
        ]
        .spacing(4)
        .align_y(Alignment::Center);
        let quick = ui
            .text_field("New event: Lunch 1 pm tomorrow", &self.quick)
            .id(quick_id())
            .on_input(Msg::Quick)
            .on_submit(Msg::QuickDone);
        let add_button = ui
            .icon_button(
                ui.symbol(glyph::PLUS, 18.0),
                Some(Msg::New(self.day, None)),
                false,
                false,
            )
            .width(32)
            .height(32);
        let mut head = column![].spacing(6);
        if narrow {
            top = top.push(add_button);
            head = head.push(top).push(quick);
        } else {
            top = top.push(quick.width(280)).push(add_button);
            head = head.push(top);
        }
        let body = match self.view {
            View::Month => self.month(cx),
            View::Week => self.hours(cx, self.span().0, 7),
            View::Day => self.hours(cx, self.day, 1),
            View::List => self.list(ui),
        };
        // A swipe sideways turns the page.
        let body = mouse_area(body).on_scroll(|d| match d {
            ScrollDelta::Lines { x, .. } => Msg::Swipe(x * 60.0),
            ScrollDelta::Pixels { x, .. } => Msg::Swipe(x),
        });
        column![head, body]
            .spacing(6)
            .padding(8)
            .height(Length::Fill)
            .into()
    }

    /// One event as a small coloured line.
    fn chip<'a>(&'a self, ui: Ui, i: usize, item: &'a Item, width: f32) -> Element<'a, Msg> {
        let picked = self.pick == Some(i);
        let hue = colour(&item.colour);
        let words = if item.at.event.start.all_day() {
            item.at.event.title.clone()
        } else {
            format!("{} {}", self.clock(item), item.at.event.title)
        };
        let fill = hue.scale_alpha(if picked { 0.55 } else if ui.dark { 0.30 } else { 0.18 });
        let ink = ui.ink();
        let inside = row![
            container(Space::new().width(3).height(CHIP - 4.0)).style(move |_| container::Style {
                background: Some(hue.into()),
                ..container::Style::default()
            }),
            text(fit(&words, width - 10.0))
                .size(12)
                .color(ink)
                .wrapping(text::Wrapping::None),
        ]
        .spacing(3)
        .align_y(Alignment::Center);
        mouse_area(
            container(inside)
                .width(Length::Fill)
                .height(CHIP)
                .padding([0, 2])
                .clip(true)
                .style(move |_| container::Style {
                    background: Some(fill.into()),
                    border: iced::border::rounded(4)
                        .width(if picked { 1 } else { 0 })
                        .color(ink),
                    ..container::Style::default()
                }),
        )
        .on_press(Msg::Edit(i))
        .into()
    }

    fn month<'a>(&'a self, cx: &'a Cx<Msg>) -> Element<'a, Msg> {
        let ui = cx.ui;
        let (first, _) = self.span();
        let numbers = if self.prefs.week_numbers { WEEKS } else { 0.0 };
        let cell_width = (cx.size.width - 16.0 - numbers - 6.0 * 2.0) / 7.0;
        // What is left under the title line, the head rows and the day names.
        let narrow = cx.size.width < 620.0;
        let above = nexus_app::BAR + if narrow { 86.0 } else { 48.0 } + 34.0;
        let cell_height = (cx.size.height - above) / 6.0 - 2.0;
        let lines = (((cell_height - 20.0) / (CHIP + 1.0)).floor() as usize).max(1);

        let mut names = row![].spacing(2);
        if self.prefs.week_numbers {
            names = names.push(Space::new().width(WEEKS - 2.0));
        }
        for i in 0..7 {
            let day = add(first, i);
            names = names.push(
                container(ui.muted(day.format("%a").to_string()).size(12)).center_x(Length::Fill),
            );
        }
        let mut grid = column![names].spacing(2).height(Length::Fill);
        for week in 0..6 {
            let mut line = row![].spacing(2).height(Length::Fill);
            if self.prefs.week_numbers {
                // The number of the week its Thursday is in.
                let thursday = (0..7)
                    .map(|i| add(first, week * 7 + i))
                    .find(|d| d.weekday() == chrono::Weekday::Thu);
                let n = thursday.map_or(0, |d| d.iso_week().week());
                line = line.push(
                    container(ui.muted(n.to_string()).size(11))
                        .center_x(WEEKS - 2.0)
                        .padding([4, 0]),
                );
            }
            for i in 0..7 {
                let day = add(first, week * 7 + i);
                line = line.push(self.cell(ui, day, lines, cell_width));
            }
            grid = grid.push(line);
        }
        grid.into()
    }

    fn cell<'a>(&'a self, ui: Ui, day: NaiveDate, lines: usize, width: f32) -> Element<'a, Msg> {
        let inside = day.month() == self.day.month();
        let today = day == self.today;
        let chosen = day == self.day;
        let number = container(
            text(day.day().to_string())
                .size(12)
                .color(if today {
                    ui.on_accent()
                } else if inside {
                    ui.ink()
                } else {
                    ui.mute()
                }),
        )
        .padding([0, 5])
        .style(move |_| container::Style {
            background: today.then(|| ui.accent().into()),
            border: iced::border::rounded(8),
            ..container::Style::default()
        });
        let all: Vec<(usize, &Item)> = self.on(day).collect();
        // The last line says how many more there are.
        let shown = if all.len() > lines { lines - 1 } else { all.len() };
        let mut content = column![number].spacing(1);
        for (i, item) in all.iter().take(shown) {
            content = content.push(self.chip(ui, *i, item, width));
        }
        if all.len() > shown {
            let more = format!("+{} more", all.len() - shown);
            content = content.push(ui.muted(fit(&more, width)).size(11));
        }
        let fill = if inside { ui.panel_fill() } else { Color::TRANSPARENT };
        let edge = if chosen { ui.accent() } else { ui.line().scale_alpha(0.5) };
        mouse_area(
            container(content)
                .width(Length::Fill)
                .height(Length::Fill)
                .padding(2)
                .clip(true)
                .style(move |_| container::Style {
                    background: Some(fill.into()),
                    border: iced::border::rounded(6)
                        .width(if chosen { 2 } else { 1 })
                        .color(edge),
                    ..container::Style::default()
                }),
        )
        .on_press(Msg::Select(day))
        .on_double_click(Msg::Open(day))
        .into()
    }

    /// Week and day: all day events on top, the hours below.
    fn hours<'a>(&'a self, cx: &'a Cx<Msg>, first: NaiveDate, days: u64) -> Element<'a, Msg> {
        let ui = cx.ui;
        let width = (cx.size.width - 16.0 - HOURS - 12.0) / days as f32 - 2.0;
        let mut heads = row![Space::new().width(HOURS - 2.0)].spacing(2);
        let mut whole = row![container(ui.muted("All day").size(11)).width(HOURS - 2.0)].spacing(2);
        let mut grid = row![self.hour_names(ui)].spacing(2);
        for n in 0..days {
            let day = add(first, n);
            let today = day == self.today;
            if days > 1 {
                let name = day.format(if width < 60.0 { "%-d" } else { "%a %-d" }).to_string();
                let kind = if today { Kind::Solid } else { Kind::Plain };
                heads = heads.push(
                    container(ui.button(name, kind, Some(Msg::Open(day)), false).height(26))
                        .center_x(Length::Fill),
                );
            }
            let mut list = column![].spacing(1).width(Length::Fill);
            let all: Vec<(usize, &Item)> =
                self.on(day).filter(|(_, i)| i.at.event.start.all_day()).collect();
            for (i, item) in all.iter().take(3) {
                list = list.push(self.chip(ui, *i, item, width));
            }
            if all.len() > 3 {
                list = list.push(ui.muted(format!("+{}", all.len() - 3)).size(11));
            }
            whole = whole.push(list);
            grid = grid.push(self.column(ui, day, width));
        }
        let mut out = column![].spacing(4).height(Length::Fill);
        // Room for the bar of the list below, so that the columns line up.
        let gap = Padding::ZERO.right(12.0);
        if days > 1 {
            out = out.push(container(heads).padding(gap));
        }
        out = out.push(container(whole).padding(gap));
        out.push(
            ui.scroll(container(grid).padding(gap))
                .id(grid_id())
                .height(Length::Fill),
        )
        .into()
    }

    fn hour_names<'a>(&self, ui: Ui) -> Element<'a, Msg> {
        column((0..24).map(|h| {
            let name = if self.h24 {
                format!("{h:02}:00")
            } else {
                let half = if h < 12 { "am" } else { "pm" };
                format!("{} {half}", (h + 11) % 12 + 1)
            };
            container(ui.muted(name).size(11))
                .width(HOURS - 2.0)
                .height(HOUR)
                .into()
        }))
        .into()
    }

    /// The timed events of one day, those at the same time side by side.
    fn column<'a>(&'a self, ui: Ui, day: NaiveDate, width: f32) -> Element<'a, Msg> {
        // (top, height, event), in pixels from midnight.
        let mut lanes: Vec<Vec<(f32, f32, usize)>> = Vec::new();
        for (i, item) in self.on(day).filter(|(_, i)| !i.at.event.start.all_day()) {
            let start = item.at.start.with_timezone(&self.local);
            let end = item.at.end.with_timezone(&self.local);
            let minutes = |t: chrono::NaiveTime| (t.hour() * 60 + t.minute()) as f32;
            let from = if start.date_naive() < day { 0.0 } else { minutes(start.time()) };
            let to = if end.date_naive() > day { 1440.0 } else { minutes(end.time()) };
            let top = (from / 60.0 * HOUR).min(24.0 * HOUR - CHIP);
            let height = ((to - from) / 60.0 * HOUR).max(CHIP);
            let free = lanes
                .iter_mut()
                .find(|l| l.last().is_none_or(|(t, h, _)| t + h <= top + 0.5));
            match free {
                Some(lane) => lane.push((top, height, i)),
                None => lanes.push(vec![(top, height, i)]),
            }
        }
        let lane_width = width / lanes.len().max(1) as f32;
        let mut over = row![].spacing(1).width(Length::Fill);
        for lane in lanes {
            let mut col = column![].width(Length::Fill);
            let mut at = 0.0;
            for (top, height, i) in lane {
                col = col.push(Space::new().height((top - at).max(0.0)));
                col = col.push(self.block(ui, i, height - 1.0, lane_width));
                at = top.max(at) + height - 1.0;
            }
            over = over.push(col);
        }
        // Behind: a line each hour; a click makes an event there.
        let line = ui.line().scale_alpha(0.5);
        let back = column((0..24u32).map(|h| {
            mouse_area(
                container(Space::new().width(Length::Fill).height(HOUR - 1.0))
                    .width(Length::Fill)
                    .padding(Padding::ZERO.top(1.0))
                    .style(move |_| container::Style {
                        border: iced::Border {
                            color: line,
                            width: 0.5,
                            radius: 0.0.into(),
                        },
                        ..container::Style::default()
                    }),
            )
            .on_double_click(Msg::New(day, Some(h)))
            .into()
        }));
        let fill = (day == self.today).then(|| ui.panel_fill());
        container(iced::widget::stack![back, over])
            .width(Length::Fill)
            .height(24.0 * HOUR)
            .style(move |_| container::Style {
                background: fill.map(Into::into),
                ..container::Style::default()
            })
            .into()
    }

    fn block<'a>(&'a self, ui: Ui, i: usize, height: f32, width: f32) -> Element<'a, Msg> {
        let item = &self.items[i];
        let picked = self.pick == Some(i);
        let hue = colour(&item.colour);
        let fill = hue.scale_alpha(if picked { 0.55 } else if ui.dark { 0.35 } else { 0.22 });
        let ink = ui.ink();
        let small = |s: String| {
            text(fit(&s, width - 6.0))
                .size(12)
                .color(ink)
                .wrapping(text::Wrapping::None)
        };
        let mut words = column![];
        if height >= 30.0 {
            words = words
                .push(small(item.at.event.title.clone()))
                .push(small(self.clock(item)));
        } else {
            words = words.push(small(format!("{} {}", self.clock(item), item.at.event.title)));
        }
        if height >= 46.0 && !item.at.event.place.is_empty() {
            words = words.push(small(item.at.event.place.clone()));
        }
        mouse_area(
            container(words)
                .width(Length::Fill)
                .height(height)
                .padding([0, 3])
                .clip(true)
                .style(move |_| container::Style {
                    background: Some(fill.into()),
                    border: iced::border::rounded(4)
                        .width(1)
                        .color(if picked { ink } else { hue }),
                    ..container::Style::default()
                }),
        )
        .on_press(Msg::Edit(i))
        .into()
    }

    fn list<'a>(&'a self, ui: Ui) -> Element<'a, Msg> {
        let mut list = column![].spacing(4);
        let mut last = None;
        for (i, item) in self.items.iter().enumerate() {
            let day = item.at.first_day.max(self.day);
            if last != Some(day) {
                last = Some(day);
                let mut name = day.format("%A %-d %B").to_string();
                if day == self.today {
                    name = format!("Today, {name}");
                }
                list = list.push(container(ui.heading(name)).padding(Padding::ZERO.top(8.0)));
            }
            let hue = colour(&item.colour);
            let time = if item.at.event.start.all_day() {
                "All day".to_owned()
            } else {
                let end = item.at.end.with_timezone(&self.local);
                let f = if self.h24 { "%H:%M" } else { "%-I:%M %p" };
                format!(
                    "{}–{}",
                    item.at.start.with_timezone(&self.local).format(f),
                    end.format(f)
                )
            };
            let mut words = column![ui.text(item.at.event.title.as_str())].width(Length::Fill);
            let under = if item.at.event.place.is_empty() {
                time
            } else {
                format!("{time} · {}", item.at.event.place)
            };
            let picked = self.pick == Some(i);
            let small = if picked { ui.on_accent() } else { ui.mute() };
            words = words.push(text(under).size(13).color(small));
            if picked {
                words = column![
                    text(item.at.event.title.as_str()).color(ui.on_accent()),
                    text(match item.at.event.place.as_str() {
                        "" => self.clock(item),
                        p => format!("{} · {p}", self.clock(item)),
                    })
                    .size(13)
                    .color(small)
                ]
                .width(Length::Fill);
            }
            let dot = container(Space::new().width(4).height(32)).style(move |_| container::Style {
                background: Some(hue.into()),
                border: iced::border::rounded(2),
                ..container::Style::default()
            });
            list = list.push(
                ui.row_button(
                    row![dot, words].spacing(10).align_y(Alignment::Center),
                    Some(Msg::Edit(i)),
                    picked,
                    false,
                )
                .height(48),
            );
        }
        if self.items.is_empty() {
            list = list.push(ui.muted("Nothing in the next three months."));
        }
        ui.scroll(list.padding(Padding::ZERO.right(12.0)))
            .height(Length::Fill)
            .into()
    }
}
