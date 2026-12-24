//! The four pages.

use super::app::{self, Msg, Page, ROW, Row, Sort, Tasks, size};
use super::graph::Graph;
use iced::widget::{Id, Space, column, container, mouse_area, row, scrollable, text};
use iced::{Alignment, Color, Element, Length, Padding};
use nexus_app::{Cx, search as search_field};
use nexus_tasks::startup::Source;
use nexus_ui::{Kind, Ui, glyph};

const NAV: f32 = 148.0;
const NUMBER: f32 = 88.0;

/// One line of the performance page's list.
pub struct Metric {
    pub name: String,
    pub now: String,
    pub sub: String,
    pub key: String,
    /// The top of the graph; 0 to fit what was seen.
    pub top: f32,
    pub color: Color,
    pub rate: bool,
    pub facts: Vec<(&'static str, String)>,
}

fn heat(ui: Ui, part: f32) -> Color {
    Color {
        a: part.clamp(0.0, 1.0) * 0.35,
        ..ui.accent()
    }
}

fn cell<'a>(words: String, width: f32, fill: Color) -> Element<'a, Msg> {
    container(text(words).size(12).wrapping(text::Wrapping::None))
        .width(width)
        .height(Length::Fill)
        .align_x(Alignment::End)
        .align_y(Alignment::Center)
        .padding([0, 8])
        .style(move |_| container::Style {
            background: Some(fill.into()),
            ..container::Style::default()
        })
        .into()
}

fn duration(secs: u64) -> String {
    let (d, h, m) = (secs / 86400, secs / 3600 % 24, secs / 60 % 60);
    if d > 0 {
        format!("{d} d {h} h")
    } else {
        format!("{h} h {m:02} min")
    }
}

fn hint<'a>(ui: Ui, words: impl Into<String>) -> Element<'a, Msg> {
    container(text(words.into()).size(12).color(ui.mute()))
        .padding([6, 16])
        .width(Length::Fill)
        .into()
}

impl Tasks {
    pub fn metrics(&self) -> Vec<Metric> {
        let Some(s) = &self.last else {
            return Vec::new();
        };
        let m = &s.machine;
        let rgb = Color::from_rgb8;
        let mut out = Vec::new();
        let mut facts = vec![
            ("Processes", s.procs.len().to_string()),
            (
                "Threads",
                s.procs
                    .iter()
                    .map(|p| u64::from(p.threads))
                    .sum::<u64>()
                    .to_string(),
            ),
            ("Up for", duration(m.uptime)),
        ];
        if let Some(mhz) = m.mhz {
            facts.insert(0, ("Speed", format!("{:.2} GHz", f64::from(mhz) / 1000.0)));
        }
        if let Some(t) = m.temperature {
            facts.push(("Temperature", format!("{t:.0} °C")));
        }
        out.push(Metric {
            name: "Processor".into(),
            now: format!("{:.0}%", m.cpu),
            sub: format!("{} threads. Scale tops out at 100%.", m.cores.len()),
            key: "cpu".into(),
            top: 100.0,
            color: rgb(0x2F, 0x8F, 0x74),
            rate: false,
            facts,
        });
        let mem = &m.memory;
        let mut facts = vec![
            (
                "Free to use",
                size(mem.total.saturating_sub(mem.used) as f64),
            ),
            ("Cached", size(mem.cached as f64)),
            (
                "Swap used",
                format!(
                    "{} of {}",
                    size(mem.swap_used as f64),
                    size(mem.swap_total as f64)
                ),
            ),
        ];
        if let Some((held, takes)) = mem.zram {
            facts.push((
                "Compressed swap",
                format!("{} in {}", size(held as f64), size(takes as f64)),
            ));
        }
        out.push(Metric {
            name: "Memory".into(),
            now: size(mem.used as f64),
            sub: format!("{} fitted.", size(mem.total as f64)),
            key: "memory".into(),
            top: mem.total as f32,
            color: rgb(0x4C, 0x7F, 0xC0),
            rate: false,
            facts,
        });
        for d in &m.disks {
            out.push(Metric {
                name: format!("Disk {}", d.name),
                now: format!("{}/s", size(f64::from(d.read + d.write))),
                sub: format!("{} drive.", size(d.size as f64)),
                key: format!("disk {}", d.name),
                top: 0.0,
                color: rgb(0x8A, 0x6F, 0xC0),
                rate: true,
                facts: vec![
                    ("Read", format!("{}/s", size(f64::from(d.read)))),
                    ("Write", format!("{}/s", size(f64::from(d.write)))),
                ],
            });
        }
        for n in &m.nets {
            out.push(Metric {
                name: format!("Network {}", n.name),
                now: format!("{}/s", size(f64::from(n.receive + n.send))),
                sub: if n.up { "Connected." } else { "Not connected." }.into(),
                key: format!("net {}", n.name),
                top: 0.0,
                color: rgb(0xC2, 0x64, 0x3F),
                rate: true,
                facts: vec![
                    ("Receive", format!("{}/s", size(f64::from(n.receive)))),
                    ("Send", format!("{}/s", size(f64::from(n.send)))),
                ],
            });
        }
        for (i, c) in m.cards.iter().enumerate() {
            let mut facts = Vec::new();
            if let Some((used, total)) = c.memory {
                facts.push((
                    "Memory",
                    format!("{} of {}", size(used as f64), size(total as f64)),
                ));
            }
            if let Some(mhz) = c.speed_mhz {
                facts.push(("Speed", format!("{mhz} MHz")));
            }
            if let Some(t) = c.temperature {
                facts.push(("Temperature", format!("{t:.0} °C")));
            }
            out.push(Metric {
                name: c.name.clone(),
                now: match (c.busy, c.speed_mhz) {
                    (Some(b), _) => format!("{b:.0}%"),
                    (None, Some(mhz)) => format!("{mhz} MHz"),
                    _ => "—".into(),
                },
                sub: if c.busy.is_none() {
                    "This driver does not say how busy it is.".into()
                } else {
                    "Scale tops out at 100%.".into()
                },
                key: format!("card{i}"),
                top: 100.0,
                color: rgb(0xA8, 0x48, 0x7A),
                rate: false,
                facts,
            });
        }
        if let Some(b) = &m.battery {
            let mut facts = vec![
                ("Charge", format!("{}%", b.percent)),
                ("State", b.state.clone()),
            ];
            if let Some(p) = b.power {
                facts.push(("Power", format!("{p:.1} W")));
            }
            out.push(Metric {
                name: "Battery".into(),
                now: b
                    .power
                    .map_or_else(|| format!("{}%", b.percent), |p| format!("{p:.1} W")),
                sub: if b.power.is_some() {
                    "Power in or out."
                } else {
                    "Charge."
                }
                .into(),
                key: "battery".into(),
                top: if b.power.is_some() { 0.0 } else { 100.0 },
                color: rgb(0x2E, 0x8B, 0x3D),
                rate: false,
                facts,
            });
        }
        out
    }

    fn graph(
        &self,
        ui: Ui,
        m: &Metric,
        span: usize,
        width: Length,
        height: f32,
        lines: bool,
    ) -> Graph {
        let values: Vec<f32> = self
            .history
            .get(&m.key)
            .map(|h| {
                h.iter()
                    .skip(h.len().saturating_sub(span + 1))
                    .copied()
                    .collect()
            })
            .unwrap_or_default();
        let top = if m.top > 0.0 {
            m.top
        } else {
            // Fit to what was seen, never so low that noise looks busy.
            let floor = if m.rate { 100_000.0 } else { 5.0 };
            values
                .iter()
                .copied()
                .filter(|v| v.is_finite())
                .fold(floor, f32::max)
                * 1.15
        };
        Graph {
            values,
            span,
            top,
            color: m.color,
            grid: ui.line(),
            back: if lines {
                Color::TRANSPARENT
            } else {
                ui.panel_fill()
            },
            width,
            height,
            lines,
        }
    }

    fn nav<'a>(&'a self, ui: Ui) -> Element<'a, Msg> {
        let icons = [
            "M4 6h16M4 12h16M4 18h10",
            "M3 13h4l3-8 4 14 3-6h4",
            "M12 3v8M7 6.5a7.5 7.5 0 1 0 10 0",
            "M12 9a3 3 0 1 0 .01 0zM12 3v3M12 18v3M3 12h3M18 12h3M5.6 5.6l2.1 2.1M16.3 16.3l2.1 2.1M5.6 18.4l2.1-2.1M16.3 7.7l2.1-2.1",
        ];
        let mut list = column![].spacing(2);
        for (page, path) in Page::ALL.iter().zip(icons) {
            let on = *page == self.page;
            let ink = if on { ui.on_accent() } else { ui.ink() };
            list = list.push(
                ui.row_button(
                    row![glyph::line(path, 16.0, ink), text(page.name()).size(13)]
                        .spacing(10)
                        .align_y(Alignment::Center),
                    Some(Msg::Page(*page)),
                    on,
                    false,
                )
                .height(34),
            );
        }
        container(list.padding(8))
            .width(NAV)
            .height(Length::Fill)
            .style(move |_| container::Style {
                background: Some(ui.panel_fill().into()),
                ..container::Style::default()
            })
            .into()
    }

    fn head<'a>(
        &'a self,
        ui: Ui,
        sort: Sort,
        name: &str,
        total: String,
        width: Length,
    ) -> Element<'a, Msg> {
        let arrow = match (self.sort == sort, self.down) {
            (false, _) => "",
            (true, true) => " ↓",
            (true, false) => " ↑",
        };
        let align = if sort == Sort::Name {
            Alignment::Start
        } else {
            Alignment::End
        };
        ui.tile_button(
            container(
                column![
                    text(total).size(15).font(nexus_ui::bold()),
                    text(format!("{name}{arrow}")).size(11).color(ui.mute()),
                ]
                .align_x(align),
            )
            .width(Length::Fill)
            .align_x(align)
            .padding([0, 8]),
            Some(Msg::Sort(sort)),
            false,
            false,
        )
        .width(width)
        .height(40)
        .into()
    }

    fn line<'a>(&'a self, ui: Ui, r: &'a Row, total: u64) -> Element<'a, Msg> {
        let on = self.selected.as_ref() == Some(&r.key);
        let ink = if on { ui.on_accent() } else { ui.ink() };
        let chevron: Element<'a, Msg> = if r.app && r.count > 1 {
            let path = if r.open {
                "M6 9l6 6 6-6"
            } else {
                "M9 6l6 6-6 6"
            };
            mouse_area(
                container(glyph::line(path, 12.0, ink))
                    .center_x(16)
                    .center_y(ROW),
            )
            .on_press(Msg::Toggle(r.key.clone()))
            .into()
        } else {
            Space::new().width(16).into()
        };
        let mut name = r.name.clone();
        if r.app && r.count > 1 {
            name.push_str(&format!(" ({})", r.count));
        }
        if r.paused {
            name.push_str(" · paused");
        }
        let font = if r.app {
            nexus_ui::bold()
        } else {
            nexus_ui::ui_font()
        };
        let tint = |part: f32| {
            if on {
                Color::TRANSPARENT
            } else {
                heat(ui, part)
            }
        };
        let cells = row![
            Space::new().width(4.0 + f32::from(r.depth) * 16.0),
            chevron,
            container(
                text(name)
                    .size(13)
                    .font(font)
                    .wrapping(text::Wrapping::None)
            )
            .width(Length::Fill)
            .center_y(ROW)
            .clip(true),
            cell(
                format!("{:.1}%", r.cpu / self.cores()),
                NUMBER,
                tint(r.cpu / 100.0)
            ),
            cell(
                size(r.memory as f64),
                NUMBER,
                tint(r.memory as f32 * 8.0 / total as f32)
            ),
            cell(
                r.disk
                    .map_or_else(|| "—".into(), |d| format!("{}/s", size(f64::from(d)))),
                NUMBER,
                tint(r.disk.unwrap_or(0.0) / 5.0e7)
            ),
        ]
        .height(ROW)
        .align_y(Alignment::Center);
        let back = if on { ui.accent() } else { Color::TRANSPARENT };
        let line = container(cells).style(move |_| container::Style {
            background: Some(back.into()),
            text_color: Some(ink),
            ..container::Style::default()
        });
        // The menu key opens the menu at the chosen row.
        let line: Element<'a, Msg> = if on {
            nexus_ui::marks::focus(line)
        } else {
            line.into()
        };
        mouse_area(line)
            .on_press(Msg::Select(r.key.clone()))
            .on_right_press(Msg::RowMenu(r.key.clone()))
            .into()
    }

    /// Shares are of the whole processor, as the total is.
    fn cores(&self) -> f32 {
        self.last
            .as_ref()
            .map_or(1, |s| s.machine.cores.len().max(1)) as f32
    }

    fn processes<'a>(&'a self, cx: &'a Cx<Msg>) -> Element<'a, Msg> {
        let ui = cx.ui;
        let tools = row![
            search_field(
                ui,
                app::SEARCH_ID,
                "Find a process",
                &self.search,
                Msg::Search
            )
            .padding([6, 12])
            .size(13)
            .width(260),
            Space::new().width(Length::Fill),
            ui.button(self.view.name(), Kind::Plain, Some(Msg::View), false),
            ui.button("End task", Kind::Solid, self.row().map(|_| Msg::End), false),
        ]
        .spacing(8)
        .align_y(Alignment::Center)
        .padding([8, 12]);
        let m = self.last.as_ref().map(|s| &s.machine);
        let disk: f32 = m.map_or(0.0, |m| m.disks.iter().map(|d| d.read + d.write).sum());
        let total = m.map_or(1, |m| m.memory.total.max(1));
        let heads = row![
            self.head(
                ui,
                Sort::Name,
                "Name",
                format!("{} shown", self.rows.len()),
                Length::Fill
            ),
            self.head(
                ui,
                Sort::Cpu,
                "Processor",
                m.map_or("—".into(), |m| format!("{:.0}%", m.cpu)),
                Length::Fixed(NUMBER)
            ),
            self.head(
                ui,
                Sort::Memory,
                "Memory",
                m.map_or("—".into(), |m| format!(
                    "{:.0}%",
                    m.memory.used as f64 / total as f64 * 100.0
                )),
                Length::Fixed(NUMBER)
            ),
            self.head(
                ui,
                Sort::Disk,
                "Disk",
                format!("{}/s", size(f64::from(disk))),
                Length::Fixed(NUMBER)
            ),
        ]
        .padding(Padding::ZERO.left(12).right(12));
        let (top, height) = self.scroll;
        let n = self.rows.len();
        let first = ((top / ROW) as usize).saturating_sub(4).min(n);
        let last = (first + (height.max(cx.size.height) / ROW) as usize + 9).min(n);
        let mut list = column![Space::new().height(first as f32 * ROW)];
        for r in &self.rows[first..last] {
            list = list.push(self.line(ui, r, total));
        }
        list = list.push(Space::new().height((n - last) as f32 * ROW));
        let body: Element<'a, Msg> = if n == 0 {
            let words = if self.last.is_none() {
                "Looking…".to_owned()
            } else {
                format!("Nothing matches “{}”.", self.search)
            };
            container(hint(ui, words)).height(Length::Fill).into()
        } else {
            ui.scroll(list.padding(Padding::ZERO.left(12).right(12)))
                .id(Id::new(app::LIST_ID))
                .on_scroll(|v: scrollable::Viewport| {
                    Msg::Scrolled(v.absolute_offset().y, v.bounds().height)
                })
                .height(Length::Fill)
                .into()
        };
        let mut page = column![tools, heads, ui.rule(), body];
        if let Some(r) = self.row() {
            let own = self.last.as_ref().and_then(|s| s.pss);
            let detail = r
                .members
                .first()
                .and_then(|&i| self.last.as_ref()?.procs.get(i))
                .map(|p| {
                    let memory = own.map_or_else(String::new, |p| {
                        format!(" · memory with its part of shared {}", size(p as f64))
                    });
                    format!("PID {}{memory} · {}", p.pid(), p.fixed.command)
                })
                .unwrap_or_default();
            page = page.push(ui.rule()).push(
                container(
                    text(detail)
                        .size(12)
                        .color(ui.mute())
                        .wrapping(text::Wrapping::None),
                )
                .padding([6, 12])
                .width(Length::Fill)
                .clip(true),
            );
        }
        page.into()
    }

    fn performance<'a>(&'a self, cx: &'a Cx<Msg>) -> Element<'a, Msg> {
        let ui = cx.ui;
        let metrics = self.metrics();
        if metrics.is_empty() {
            return hint(ui, "Looking…");
        }
        let at = self.metric.min(metrics.len() - 1);
        let span = self.minutes as usize * 60;
        let mut list = column![].spacing(4).padding(8);
        for (i, m) in metrics.iter().enumerate() {
            let on = i == at;
            let ink = if on { ui.on_accent() } else { ui.ink() };
            let small = self.graph(ui, m, 60, Length::Fixed(52.0), 32.0, false);
            list = list.push(
                ui.row_button(
                    row![
                        Element::from(small),
                        column![
                            text(m.name.clone()).size(13).wrapping(text::Wrapping::None),
                            text(m.now.clone())
                                .size(12)
                                .color(if on { ink } else { ui.mute() }),
                        ]
                    ]
                    .spacing(10)
                    .align_y(Alignment::Center),
                    Some(Msg::Metric(i)),
                    on,
                    false,
                )
                .height(48),
            );
        }
        let m = &metrics[at];
        let mut spans = row![].spacing(4);
        for n in [1, 5, 60] {
            spans = spans.push(ui.button(
                format!("{n} min"),
                if self.minutes == n {
                    Kind::Solid
                } else {
                    Kind::Plain
                },
                Some(Msg::Minutes(n)),
                false,
            ));
        }
        let mut body = column![
            row![
                text(m.name.clone()).size(22).font(nexus_ui::bold()),
                Space::new().width(Length::Fill),
                text(m.now.clone()).size(20),
            ]
            .align_y(Alignment::Center),
            text(m.sub.clone()).size(12).color(ui.mute()),
            Element::from(self.graph(ui, m, span, Length::Fill, 200.0, true)),
            row![
                text(format!(
                    "{} ago",
                    if self.minutes == 1 {
                        "1 minute".into()
                    } else {
                        format!("{} minutes", self.minutes)
                    }
                ))
                .size(11)
                .color(ui.mute()),
                Space::new().width(Length::Fill),
                spans,
                Space::new().width(Length::Fill),
                text("Now").size(11).color(ui.mute()),
            ]
            .align_y(Alignment::Center),
        ]
        .spacing(10)
        .padding(16);
        let columns = (((cx.size.width - NAV - 190.0 - 32.0) / 140.0) as usize).clamp(1, 5);
        for chunk in m.facts.chunks(columns) {
            let mut line = row![].spacing(12);
            for (k, v) in chunk {
                line = line.push(
                    column![text(*k).size(11).color(ui.mute()), text(v.clone()).size(15),]
                        .width(Length::FillPortion(1)),
                );
            }
            for _ in chunk.len()..columns {
                line = line.push(Space::new().width(Length::FillPortion(1)));
            }
            body = body.push(line);
        }
        if m.key == "cpu"
            && let Some(s) = &self.last
        {
            body = body.push(text("Each thread").size(11).color(ui.mute()));
            let each = (((cx.size.width - NAV - 190.0 - 32.0) / 96.0) as usize).clamp(2, 8);
            let cores: Vec<usize> = (0..s.machine.cores.len().min(128)).collect();
            for chunk in cores.chunks(each) {
                let mut line = row![].spacing(6);
                for &i in chunk {
                    let core = Metric {
                        name: String::new(),
                        now: String::new(),
                        sub: String::new(),
                        key: format!("core{i}"),
                        top: 100.0,
                        color: m.color,
                        rate: false,
                        facts: Vec::new(),
                    };
                    line = line.push(Element::from(self.graph(
                        ui,
                        &core,
                        span,
                        Length::FillPortion(1),
                        36.0,
                        false,
                    )));
                }
                for _ in chunk.len()..each {
                    line = line.push(Space::new().width(Length::FillPortion(1)));
                }
                body = body.push(line);
            }
        }
        row![
            container(ui.scroll(list)).width(190).height(Length::Fill),
            ui.scroll(body).width(Length::Fill).height(Length::Fill),
        ]
        .into()
    }

    fn startup_page<'a>(&'a self, cx: &'a Cx<Msg>) -> Element<'a, Msg> {
        let ui = cx.ui;
        let mut list = column![].spacing(2).padding([0, 12]);
        for (i, e) in self.startup.iter().enumerate() {
            let on = i == self.startup_at;
            let kind = match e.source {
                Source::Autostart(_) => "App",
                Source::Service(_) => "Service",
            };
            let back = if on { ui.hover() } else { Color::TRANSPARENT };
            let line = row![
                text(e.name.clone())
                    .size(13)
                    .width(Length::Fill)
                    .wrapping(text::Wrapping::None),
                text(kind).size(12).color(ui.mute()).width(70),
                text(e.took.clone().unwrap_or_else(|| "—".into()))
                    .size(12)
                    .color(ui.mute())
                    .width(80),
                ui.toggle(e.on, Some(Msg::Switch(i)), false),
            ]
            .spacing(10)
            .align_y(Alignment::Center);
            list = list.push(container(line).padding([4, 8]).height(36).style(move |_| {
                container::Style {
                    background: Some(back.into()),
                    border: iced::border::rounded(8),
                    ..container::Style::default()
                }
            }));
        }
        let mut page = column![hint(
            ui,
            "These open when you sign in. The time is what the last start took."
        )];
        if let Some(n) = &self.startup_note {
            page = page.push(hint(ui, n.clone()));
        }
        page.push(ui.scroll(list).height(Length::Fill)).into()
    }

    fn services_page<'a>(&'a self, cx: &'a Cx<Msg>) -> Element<'a, Msg> {
        let ui = cx.ui;
        let tools = row![
            search_field(
                ui,
                app::SEARCH_ID,
                "Find a service",
                &self.filter,
                Msg::Filter
            )
            .padding([6, 12])
            .size(13)
            .width(260),
            Space::new().width(Length::Fill),
            ui.button(
                "System",
                if self.user { Kind::Plain } else { Kind::Solid },
                Some(Msg::UserServices(false)),
                false
            ),
            ui.button(
                "Mine",
                if self.user { Kind::Solid } else { Kind::Plain },
                Some(Msg::UserServices(true)),
                false
            ),
        ]
        .spacing(8)
        .align_y(Alignment::Center)
        .padding([8, 12]);
        let shown = self.shown_units();
        // Only what is around the chosen one is built.
        let at = shown.iter().position(|u| u.0 == self.unit_at).unwrap_or(0);
        let from = at.saturating_sub(100);
        let mut list = column![].spacing(2).padding([0, 12]);
        for &(i, u) in shown.iter().skip(from).take(300) {
            let on = i == self.unit_at;
            let back = if on { ui.hover() } else { Color::TRANSPARENT };
            let color = match u.state.as_str() {
                "active" => ui.states().charge,
                "failed" => ui.states().low,
                _ => ui.mute(),
            };
            let line = row![
                column![
                    text(u.name.trim_end_matches(".service").to_owned())
                        .size(13)
                        .wrapping(text::Wrapping::None),
                    text(u.what.clone())
                        .size(11)
                        .color(ui.mute())
                        .wrapping(text::Wrapping::None),
                ]
                .width(Length::Fill)
                .clip(true),
                text(u.sub.clone()).size(12).color(color).width(72),
                ui.button("…", Kind::Plain, Some(Msg::UnitMenu(i)), false),
            ]
            .spacing(10)
            .align_y(Alignment::Center);
            list = list.push(
                mouse_area(container(line).padding([4, 8]).height(40).style(move |_| {
                    container::Style {
                        background: Some(back.into()),
                        border: iced::border::rounded(8),
                        ..container::Style::default()
                    }
                }))
                .on_press(Msg::Unit(i))
                .on_right_press(Msg::UnitMenu(i)),
            );
        }
        let mut page = column![tools, ui.rule()];
        if let Some(n) = &self.services_note {
            page = page.push(hint(ui, n.clone()));
        }
        page.push(ui.scroll(list).height(Length::Fill)).into()
    }

    pub fn log_view<'a>(&'a self, cx: &'a Cx<Msg>) -> Option<Element<'a, Msg>> {
        let ui = cx.ui;
        let (name, lines) = self.log.as_ref()?;
        let mut list = column![];
        for l in lines {
            list = list.push(text(l.clone()).size(11).font(nexus_ui::mono()));
        }
        let body = column![
            text(format!("Log of {name}"))
                .size(15)
                .font(nexus_ui::bold()),
            ui.scroll(list).height(Length::Fill).anchor_bottom(),
            row![
                Space::new().width(Length::Fill),
                ui.button("Close", Kind::Solid, Some(Msg::CloseSheet), false)
            ],
        ]
        .spacing(10);
        Some(
            ui.panel(body, 14.0)
                .padding(14)
                .width((cx.size.width - 32.0).min(820.0))
                .height((cx.size.height - 64.0).min(480.0))
                .into(),
        )
    }

    pub fn all<'a>(&'a self, cx: &'a Cx<Msg>) -> Element<'a, Msg> {
        let body = match self.page {
            Page::Processes => self.processes(cx),
            Page::Performance => self.performance(cx),
            Page::Startup => self.startup_page(cx),
            Page::Services => self.services_page(cx),
        };
        row![
            self.nav(cx.ui),
            cx.arrive(container(body).width(Length::Fill).height(Length::Fill))
        ]
        .into()
    }
}
