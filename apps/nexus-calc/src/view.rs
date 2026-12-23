//! How the calculator looks: the display, the keys and the history.

use crate::{Calculator, Field, Msg};
use iced::{
    Alignment, Element, Length, Padding, Size,
    widget::{Space, column, container, mouse_area, row, text},
};
use nexus_app::{Cx, Ui, sidebar};
use nexus_calc::model::{DateTask, Mode, Press};
use shell_core::calc::prog::Base;
use shell_core::calc::{Angle, Grouping, units};

const HISTORY: f32 = 210.0;
const SIDE: f32 = 140.0;
const GAP: f32 = 6.0;

/// How a button is drawn.
#[derive(Clone, Copy, PartialEq)]
enum Look {
    Number,
    Sign,
    Quiet,
    Equals,
}

struct Button {
    label: String,
    msg: Msg,
    look: Look,
    on: bool,
    live: bool,
}

fn button(label: impl Into<String>, msg: Msg, look: Look) -> Button {
    Button {
        label: label.into(),
        msg,
        look,
        on: false,
        live: true,
    }
}

fn put(label: &str, text: &str) -> Button {
    let number = text.len() == 1 && text.chars().all(|c| c.is_ascii_hexdigit() || c == '.');
    let look = if number { Look::Number } else { Look::Sign };
    button(label, Msg::Press(Press::Put(text.into())), look)
}

fn act(label: &str, press: Press, look: Look) -> Button {
    button(label, Msg::Press(press), look)
}

impl Calculator {
    /// The keys of the mode, row by row.
    fn keys(&self) -> Vec<Vec<Button>> {
        let c = &self.calc;
        let digit = |d: &str| put(d, d);
        let point = || {
            let p = c.style.decimal.to_string();
            let mut b = put(&p, &p);
            b.look = Look::Number;
            b
        };
        let equals = || act("=", Press::Equals, Look::Equals);
        let clear = || act("C", Press::Clear, Look::Sign);
        let ce = || act("CE", Press::ClearEntry, Look::Sign);
        let back = || act("⌫", Press::Back, Look::Sign);
        let sign = || act("±", Press::Sign, Look::Number);
        match c.mode {
            Mode::Standard => {
                let memory = c.memory.is_some();
                let mut m = vec![
                    act("MC", Press::MemoryClear, Look::Quiet),
                    act("MR", Press::MemoryRecall, Look::Quiet),
                    act("M+", Press::MemoryAdd, Look::Quiet),
                    act("M−", Press::MemorySubtract, Look::Quiet),
                ];
                m[0].live = memory;
                m[1].live = memory;
                vec![
                    m,
                    vec![put("%", "%"), ce(), clear(), back()],
                    vec![put("(", "("), put(")", ")"), put("x²", "²"), put("÷", "÷")],
                    vec![digit("7"), digit("8"), digit("9"), put("×", "×")],
                    vec![digit("4"), digit("5"), digit("6"), put("−", "−")],
                    vec![digit("1"), digit("2"), digit("3"), put("+", "+")],
                    vec![sign(), digit("0"), point(), equals()],
                ]
            }
            Mode::Scientific => {
                let inv = c.inverse;
                let angle = match c.angle {
                    Angle::Degrees => "DEG",
                    Angle::Radians => "RAD",
                };
                let trig = |name: &str| {
                    let f = if inv { format!("a{name}") } else { name.into() };
                    let label = if inv {
                        format!("{name}⁻¹")
                    } else {
                        name.into()
                    };
                    put(&label, &format!("{f}("))
                };
                let mut second = act("inv", Press::Inverse, Look::Quiet);
                second.on = inv;
                vec![
                    vec![
                        second,
                        act(angle, Press::ToggleAngle, Look::Quiet),
                        trig("sin"),
                        trig("cos"),
                        trig("tan"),
                    ],
                    vec![
                        put("ln", "ln("),
                        put("log", "log("),
                        put("eˣ", "e^("),
                        put("π", "π"),
                        put("e", "e"),
                    ],
                    vec![
                        put("x²", "²"),
                        put("xʸ", "^"),
                        put("√", "√("),
                        put("n!", "!"),
                        put("1/x", "1÷("),
                    ],
                    vec![
                        put("(", "("),
                        put(")", ")"),
                        put("mod", " mod "),
                        put("%", "%"),
                        put("÷", "÷"),
                    ],
                    vec![digit("7"), digit("8"), digit("9"), back(), put("×", "×")],
                    vec![digit("4"), digit("5"), digit("6"), ce(), put("−", "−")],
                    vec![digit("1"), digit("2"), digit("3"), clear(), put("+", "+")],
                    vec![sign(), digit("0"), point(), equals()],
                ]
            }
            Mode::Programmer => {
                let radix = c.base.radix();
                let d = |d: &str| {
                    let mut b = put(d, d);
                    b.look = Look::Number;
                    b.live = u32::from_str_radix(d, 16).is_ok_and(|v| v < radix);
                    b
                };
                let op = |label: &str| put(label, &format!(" {label} "));
                vec![
                    vec![
                        op("AND"),
                        op("OR"),
                        op("XOR"),
                        put("NOT", "NOT "),
                        op("<<"),
                        op(">>"),
                    ],
                    vec![
                        d("A"),
                        d("B"),
                        put("(", "("),
                        put(")", ")"),
                        op("mod"),
                        put("÷", "÷"),
                    ],
                    vec![d("C"), d("D"), d("7"), d("8"), d("9"), put("×", "×")],
                    vec![d("E"), d("F"), d("4"), d("5"), d("6"), put("−", "−")],
                    vec![clear(), back(), d("1"), d("2"), d("3"), put("+", "+")],
                    vec![ce(), sign(), d("0"), equals()],
                ]
            }
            Mode::Convert => vec![
                vec![digit("7"), digit("8"), digit("9"), back()],
                vec![digit("4"), digit("5"), digit("6"), clear()],
                vec![digit("1"), digit("2"), digit("3"), ce()],
                vec![
                    sign(),
                    digit("0"),
                    point(),
                    button("⇅", Msg::Swap, Look::Sign),
                ],
            ],
            Mode::Date => Vec::new(),
        }
    }

    /// Everything Tab steps through, in the order it is drawn.
    pub fn controls(&self, size: Size) -> Vec<Msg> {
        let mut all = Vec::new();
        match self.calc.mode {
            Mode::Programmer => {
                all.extend([8, 16, 32, 64].map(Msg::Word));
                all.extend(Base::ALL.map(Msg::Base));
                all.extend((0..self.calc.word.0).rev().map(Msg::Bit));
            }
            Mode::Convert => {
                if size.width >= crate::WIDE {
                    all.extend((0..units::CATEGORIES.len()).map(Msg::Category));
                } else {
                    all.push(Msg::PickCategory);
                }
                all.extend([Msg::PickUnit(true), Msg::PickUnit(false)]);
            }
            _ => {}
        }
        all.extend(
            self.keys()
                .into_iter()
                .flatten()
                .filter(|b| b.live)
                .map(|b| b.msg),
        );
        all
    }

    fn draw_keys<'a>(&self, ui: Ui, first: usize, max: f32) -> Element<'a, Msg> {
        let mut index = first;
        let mut grid = column![].spacing(GAP);
        for keys in self.keys() {
            let quiet = keys.iter().all(|b| b.look == Look::Quiet);
            let mut line = row![].spacing(GAP);
            // The last row has a wide equals.
            let wide = keys.len() < 6 && keys.iter().any(|b| b.look == Look::Equals);
            let columns = keys.len();
            for b in keys {
                let ring = b.live && self.ring == Some(index);
                index += usize::from(b.live);
                let size = match b.look {
                    Look::Number => 20.0,
                    Look::Quiet => 13.0,
                    _ if b.label.chars().count() > 2 => 14.0,
                    _ => 18.0,
                };
                let color = match b.look {
                    _ if !b.live => ui.mute().scale_alpha(0.5),
                    Look::Equals => ui.on_accent(),
                    _ if b.on => ui.on_accent(),
                    _ => ui.ink(),
                };
                let face = container(text(b.label).size(size).color(color)).center(Length::Fill);
                let filled = b.look == Look::Equals || b.on;
                let key = ui
                    .tile_button(face, b.live.then_some(b.msg), filled, ring)
                    .width(Length::Fill)
                    .height(Length::Fill);
                let fill = match b.look {
                    Look::Number => ui.panel_fill(),
                    Look::Sign => ui.panel_fill().scale_alpha(0.55),
                    _ => iced::Color::TRANSPARENT,
                };
                let portion = match b.look {
                    Look::Equals if wide && columns == 4 && self.calc.mode != Mode::Standard => 2,
                    Look::Equals if self.calc.mode == Mode::Programmer => 3,
                    _ => 1,
                };
                line = line.push(
                    container(key)
                        .width(Length::FillPortion(portion))
                        .height(Length::Fill)
                        .style(move |_| container::Style {
                            background: Some(fill.into()),
                            border: iced::Border {
                                radius: 12.0.into(),
                                ..iced::Border::default()
                            },
                            ..container::Style::default()
                        }),
                );
            }
            let height = if quiet {
                Length::Fixed(30.0)
            } else {
                Length::Fill
            };
            grid = grid.push(line.height(height));
        }
        container(grid).max_height(max).into()
    }

    /// The digits of the entry with their groups set apart, and the cursor.
    fn sum_line<'a>(&self, ui: Ui, width: f32) -> Element<'a, Msg> {
        let c = &self.calc;
        let chars = &c.entry.chars;
        if chars.is_empty() {
            return row![caret(ui, 44.0), text("0").size(44).color(ui.mute())]
                .align_y(Alignment::Center)
                .into();
        }
        let size: f32 = match chars.len() {
            0..=13 => 44.0,
            14..=20 => 32.0,
            21..=60 => 24.0,
            _ => 16.0,
        };
        // Where a group separator goes before the character, in whole parts.
        let mut apart = vec![false; chars.len()];
        let plain = c.mode != Mode::Programmer && c.style.grouping != Grouping::None;
        let mut i = 0;
        while plain && i < chars.len() {
            let start = i;
            while i < chars.len() && chars[i].is_ascii_digit() {
                i += 1;
            }
            let after_point = start > 0 && matches!(chars[start - 1], '.' | ',');
            if i > start && !after_point {
                let digits: String = chars[start..i].iter().collect();
                let mut at = start;
                for g in c.style.group(&digits).split(c.style.separator()) {
                    if at > start {
                        apart[at] = true;
                    }
                    at += g.len();
                }
            }
            i += usize::from(i == start);
        }
        let per_line = ((width / (size * 0.62)) as usize).max(8);
        let mut lines = column![].align_x(Alignment::End);
        let mut line = row![].align_y(Alignment::Center);
        for (i, ch) in chars.iter().enumerate() {
            if i > 0 && i % per_line == 0 {
                lines = lines.push(line);
                line = row![].align_y(Alignment::Center);
            }
            if i == c.entry.cursor {
                line = line.push(caret(ui, size));
            }
            if apart[i] {
                line = line.push(
                    text(c.style.separator().to_string())
                        .size(size)
                        .color(ui.mute()),
                );
            }
            let glyph = text(ch.to_string()).size(size).color(ui.ink());
            line = line.push(mouse_area(glyph).on_press(Msg::Press(Press::Cursor(i + 1))));
        }
        if c.entry.cursor == chars.len() {
            line = line.push(caret(ui, size));
        }
        lines.push(line).into()
    }

    fn display<'a>(&self, ui: Ui, width: f32, height: Length) -> Element<'a, Msg> {
        let c = &self.calc;
        let states = ui.states();
        let (above, colour) = if let Some(e) = &c.error {
            (e.clone(), states.low)
        } else if let Some((sum, _)) = &c.done {
            (format!("{sum} ="), ui.mute())
        } else {
            (
                c.preview().map(|p| format!("= {p}")).unwrap_or_default(),
                ui.mute(),
            )
        };
        let main: Element<'a, Msg> = match &c.done {
            Some((_, v)) => {
                let shown = v.show(&c.style).replace('-', "−");
                let size = match shown.chars().count() {
                    0..=14 => 44.0,
                    15..=22 => 32.0,
                    _ => 22.0,
                };
                text(shown).size(size).color(ui.ink()).into()
            }
            None => self.sum_line(ui, width),
        };
        let shown = column![text(above).size(16).color(colour), main]
            .spacing(4)
            .align_x(Alignment::End);
        mouse_area(
            container(shown)
                .width(Length::Fill)
                .height(height)
                .align_x(Alignment::End)
                .align_y(Alignment::End)
                .padding([4, 8])
                .clip(true),
        )
        .on_right_press(Msg::DisplayMenu)
        .into()
    }

    fn programmer<'a>(&self, ui: Ui, width: f32) -> Element<'a, Msg> {
        let c = &self.calc;
        let mut index = 0;
        let mut ring = || {
            index += 1;
            self.ring == Some(index - 1)
        };
        let mut words = row![].spacing(2);
        for bits in [8, 16, 32, 64] {
            let on = c.word.0 == bits;
            let face = container(text(format!("{bits} bit")).size(12)).center(Length::Fill);
            words = words.push(
                ui.tile_button(face, Some(Msg::Word(bits)), on, ring())
                    .width(56)
                    .height(24),
            );
        }
        let value = c.bits().ok();
        let mut bases = column![];
        for base in Base::ALL {
            let shown =
                value.map_or_else(String::new, |v| grouped(&c.word.write(v.bits, base), base));
            let on = c.base == base;
            let color = if on { ui.on_accent() } else { ui.ink() };
            let size = if shown.len() > 48 { 10.0 } else { 13.0 };
            let line = row![
                text(base.name()).size(11).color(color).width(34),
                text(shown).size(size).font(nexus_ui::mono()).color(color),
            ]
            .align_y(Alignment::Center);
            bases = bases.push(
                ui.tile_button(
                    container(line).center_y(Length::Fill).padding([0, 10]),
                    Some(Msg::Base(base)),
                    on,
                    ring(),
                )
                .width(Length::Fill)
                .height(23),
            );
        }
        // Sixteen to a row, in groups of four; the highest first.
        let cell = ((width - 16.0 - 3.0 * 10.0) / 16.0).clamp(12.0, 26.0);
        let mut grid = column![].spacing(1);
        for line in (0..c.word.0.div_ceil(16)).rev() {
            let low = line * 16;
            let high = (low + 16).min(c.word.0);
            let mut cells = row![].align_y(Alignment::Center);
            for bit in (low..high).rev() {
                let set = value.is_some_and(|v| v.bits >> bit & 1 == 1);
                let face = container(
                    text(if set { "1" } else { "0" })
                        .size(13)
                        .font(nexus_ui::mono())
                        // The accent is too pale to read on a light surface.
                        .color(match (set, ui.dark) {
                            (true, true) => ui.accent(),
                            (true, false) => ui.ink(),
                            _ => ui.mute(),
                        }),
                )
                .center(Length::Fill);
                cells = cells.push(
                    ui.tile_button(face, Some(Msg::Bit(bit)), false, ring())
                        .width(cell)
                        .height(20),
                );
                if bit % 4 == 0 && bit > low {
                    cells = cells.push(Space::new().width(10));
                }
            }
            let label = text(format!("{low}")).size(10).color(ui.mute());
            grid = grid.push(
                row![cells, label.width(18)]
                    .spacing(4)
                    .align_y(Alignment::Center),
            );
        }
        column![
            words,
            bases,
            // Room for 64 bits always, so that nothing above moves.
            container(grid)
                .width(Length::Fill)
                .height(4.0 * 21.0)
                .align_x(Alignment::Center)
        ]
        .spacing(6)
        .into()
    }

    fn convert<'a>(&self, cx: &Cx<Msg>, width: f32, mut index: usize) -> Element<'a, Msg> {
        let ui = cx.ui;
        let c = &self.calc;
        let set = units::CATEGORIES[c.category].units;
        let mut ring = || {
            index += 1;
            self.ring == Some(index - 1)
        };
        let unit = |from: bool, focused: bool| {
            let u = &set[if from { c.from } else { c.to }];
            let label = format!("{} ({})  ▾", u.name, u.symbol);
            let face = container(text(label).size(13))
                .center_y(Length::Fill)
                .padding([0, 10]);
            ui.well(
                ui.tile_button(face, Some(Msg::PickUnit(from)), false, focused)
                    .height(30),
                8.0,
            )
        };
        let from_unit = unit(true, ring());
        let to_unit = unit(false, ring());
        let answer = c
            .converted_text()
            .map_or_else(|| "—".into(), |v| v.replace('-', "−"));
        let size = if answer.chars().count() > 16 {
            24.0
        } else {
            36.0
        };
        let one = units::convert(&shell_core::calc::Num::int(1), &set[c.from], &set[c.to])
            .ok()
            .filter(|_| units::CATEGORIES[c.category].name != "Temperature")
            .map(|v| {
                format!(
                    "1 {} = {} {}",
                    set[c.from].symbol,
                    v.rounded_to(8).show(&c.style),
                    set[c.to].symbol
                )
            })
            .unwrap_or_default();
        let preview = c.preview().map(|p| format!("= {p}")).unwrap_or_default();
        column![
            container(from_unit).align_right(Length::Fill),
            container(self.sum_line(ui, width))
                .align_right(Length::Fill)
                .clip(true),
            container(
                text(c.error.clone().unwrap_or(preview))
                    .size(13)
                    .color(ui.mute())
            )
            .align_right(Length::Fill),
            ui.rule(),
            container(to_unit).align_right(Length::Fill),
            mouse_area(
                container(text(answer).size(size).color(ui.ink())).align_right(Length::Fill)
            )
            .on_right_press(Msg::DisplayMenu),
            container(text(one).size(13).color(ui.mute())).align_right(Length::Fill),
        ]
        .spacing(6)
        .padding([0, 4])
        .into()
    }

    fn date<'a>(&'a self, ui: Ui) -> Element<'a, Msg> {
        let d = &self.calc.dates;
        let tasks = [DateTask::Between, DateTask::Shift, DateTask::Age];
        let tabs = ui.segmented(
            &["Days between", "Add or subtract", "Age"],
            tasks.iter().position(|t| *t == d.task).unwrap_or(0),
            move |i| Msg::Task(tasks[i]),
            None,
        );
        let field = |label: &'a str, value: &'a str, field: Field, hint: &str| {
            column![
                text(label).size(12).color(ui.mute()),
                ui.text_field(hint, value)
                    .on_input(move |t| Msg::Date(field, t)),
            ]
            .spacing(4)
        };
        let date = |label, value, f| field(label, value, f, "DD-MM-YYYY");
        let inputs: Element<'a, Msg> = match d.task {
            DateTask::Between => row![
                date("From", &d.from, Field::From),
                date("To", &d.to, Field::To)
            ]
            .spacing(10)
            .into(),
            DateTask::Shift => column![
                date("Start", &d.from, Field::From),
                ui.segmented(
                    &["Add", "Subtract"],
                    usize::from(d.back),
                    |i| Msg::Shift(i == 1),
                    None
                ),
                row![
                    field("Years", &d.years, Field::Years, "0"),
                    field("Months", &d.months, Field::Months, "0"),
                    field("Days", &d.days, Field::Days, "0"),
                ]
                .spacing(10),
            ]
            .spacing(12)
            .into(),
            DateTask::Age => row![
                date("Born on", &d.birth, Field::Birth),
                date("On", &d.to, Field::To)
            ]
            .spacing(10)
            .into(),
        };
        let answer: Element<'a, Msg> = match self.calc.date_answer() {
            Some((main, below)) => {
                let size = if main.chars().count() > 24 {
                    22.0
                } else {
                    30.0
                };
                mouse_area(
                    column![
                        text(main).size(size).color(ui.ink()),
                        text(below).size(14).color(ui.mute()),
                    ]
                    .spacing(6),
                )
                .on_right_press(Msg::DisplayMenu)
                .into()
            }
            None => ui.muted("Enter a date as day, month, year").size(14).into(),
        };
        let page = column![
            tabs,
            inputs,
            ui.well(container(answer).width(Length::Fill).padding(16), 12.0),
        ]
        .spacing(16)
        .max_width(520);
        container(ui.scroll(page))
            .width(Length::Fill)
            .align_x(Alignment::Center)
            .padding([8, 16])
            .into()
    }

    /// A past answer with its digits grouped, unless it is a programmer's.
    fn past_result(&self, sum: &str, result: &str) -> String {
        let style = self.calc.style;
        if Base::ALL
            .iter()
            .any(|b| sum.starts_with(&format!("{} ", b.name())))
        {
            return result.to_owned();
        }
        shell_core::calc::evaluate(result, Angle::Degrees, &style)
            .map_or_else(|_| result.to_owned(), |v| v.show(&style).replace('-', "−"))
    }

    fn history<'a>(&self, ui: Ui) -> Element<'a, Msg> {
        let h = &self.calc.history;
        let mut list = column![].spacing(2);
        for (i, p) in h.list.iter().enumerate() {
            let on = self.past == Some(i);
            let small = if on { ui.on_accent() } else { ui.mute() };
            let big = if on { ui.on_accent() } else { ui.ink() };
            let pin = if p.pinned { "● " } else { "" };
            let lines = column![
                text(format!("{pin}{}", clipped(&p.sum, 30)))
                    .size(12)
                    .color(small),
                text(clipped(&self.past_result(&p.sum, &p.result), 22))
                    .size(16)
                    .color(big),
            ]
            .width(Length::Fill)
            .align_x(Alignment::End);
            let face = container(lines).padding([4, 8]);
            let item = ui
                .tile_button(face, Some(Msg::Use(i)), on, false)
                .width(Length::Fill);
            list = list.push(mouse_area(item).on_right_press(Msg::PastMenu(i)));
        }
        let empty = if h.off {
            "History is off"
        } else {
            "Nothing yet"
        };
        let body: Element<'a, Msg> = if h.list.is_empty() {
            container(ui.muted(empty).size(13))
                .center(Length::Fill)
                .into()
        } else {
            ui.scroll(list.padding(Padding::ZERO.right(8)))
                .height(Length::Fill)
                .into()
        };
        let keep = row![
            ui.muted("Keep history").size(12).width(Length::Fill),
            ui.toggle(!h.off, Some(Msg::KeepHistory), false),
        ]
        .align_y(Alignment::Center);
        // The switch stays at the bottom whether there is a Clear or not.
        let mut foot = column![].spacing(6);
        if h.list.iter().any(|p| !p.pinned) {
            let face = container(text("Clear").size(13)).center(Length::Fill);
            foot = foot.push(
                ui.well(
                    ui.tile_button(face, Some(Msg::AskClear), false, false)
                        .width(Length::Fill)
                        .height(32),
                    8.0,
                ),
            );
        }
        let foot = foot.push(keep);
        container(column![body, foot].spacing(8))
            .padding(10)
            .height(Length::Fill)
            .into()
    }

    pub fn page<'a>(&'a self, cx: &'a Cx<Msg>) -> Element<'a, Msg> {
        let ui = cx.ui;
        let size = cx.size;
        let mode = self.calc.mode;
        let pad = Padding {
            top: 0.0,
            right: 12.0,
            bottom: 12.0,
            left: 12.0,
        };
        if self.history_open {
            return self.history(ui);
        }
        match mode {
            Mode::Date => self.date(ui),
            Mode::Convert => {
                let wide = size.width >= crate::WIDE;
                let categories = if wide { units::CATEGORIES.len() } else { 1 };
                let room = if wide { size.width - SIDE } else { size.width };
                let mut left = column![].spacing(8);
                if !wide {
                    let name = format!("{}  ▾", units::CATEGORIES[self.calc.category].name);
                    let face = container(text(name).size(13)).center(Length::Fill);
                    left = left.push(
                        ui.well(
                            ui.tile_button(
                                face,
                                Some(Msg::PickCategory),
                                false,
                                self.ring == Some(0),
                            )
                            .width(140)
                            .height(30),
                            8.0,
                        ),
                    );
                }
                let keys = self.draw_keys(ui, categories + 2, 300.0);
                left = left
                    .push(self.convert(cx, room - 40.0, categories))
                    .push(container(keys).height(Length::Fill).align_y(Alignment::End));
                let body = container(left).padding(pad).center_x(Length::Fill);
                if wide {
                    let names: Vec<&str> = units::CATEGORIES.iter().map(|c| c.name).collect();
                    let focused = self.ring.filter(|r| *r < names.len());
                    row![
                        sidebar(ui, &names, self.calc.category, focused, SIDE, Msg::Category),
                        body
                    ]
                    .spacing(8)
                    .into()
                } else {
                    body.into()
                }
            }
            _ => {
                let beside = self.beside(size.width);
                let room = if beside {
                    size.width - HISTORY
                } else {
                    size.width
                } - 24.0;
                let main: Element<'a, Msg> = if mode == Mode::Programmer {
                    let first = 8 + self.calc.word.0 as usize;
                    column![
                        self.display(ui, room - 16.0, Length::Fill),
                        self.programmer(ui, room),
                        container(self.draw_keys(ui, first, 280.0)).height(Length::FillPortion(3)),
                    ]
                    .spacing(8)
                    .into()
                } else {
                    column![
                        self.display(ui, room - 16.0, Length::FillPortion(2)),
                        container(self.draw_keys(ui, 0, f32::INFINITY))
                            .height(Length::FillPortion(7)),
                    ]
                    .spacing(8)
                    .into()
                };
                let main = container(main).padding(pad).width(Length::Fill);
                if beside {
                    let side = container(self.history(ui)).width(HISTORY).style(move |_| {
                        container::Style {
                            background: Some(ui.panel_fill().scale_alpha(0.6).into()),
                            ..container::Style::default()
                        }
                    });
                    row![main, side].into()
                } else {
                    main.into()
                }
            }
        }
    }
}

fn caret<'a, M: 'a>(ui: Ui, size: f32) -> Element<'a, M> {
    let color = ui.accent();
    container(Space::new().width(2).height(size))
        .style(move |_| container::Style {
            background: Some(color.into()),
            ..container::Style::default()
        })
        .into()
}

fn clipped(s: &str, max: usize) -> String {
    let n = s.chars().count();
    if n <= max {
        return s.to_owned();
    }
    let tail: String = s.chars().skip(n - max + 1).collect();
    format!("…{tail}")
}

/// Hex and binary in fours, octal in threes, for reading.
fn grouped(digits: &str, base: Base) -> String {
    let size = match base {
        Base::Hex | Base::Bin => 4,
        Base::Oct => 3,
        Base::Dec => return digits.replace('-', "−"),
    };
    let chars: Vec<char> = digits.chars().collect();
    let first = chars.len() % size;
    let mut out = String::new();
    for (i, c) in chars.iter().enumerate() {
        if i > 0 && (i + size - first).is_multiple_of(size) {
            out.push(' ');
        }
        out.push(*c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_from_the_right() {
        assert_eq!(grouped("1FFFF", Base::Hex), "1 FFFF");
        assert_eq!(grouped("11110000", Base::Bin), "1111 0000");
        assert_eq!(grouped("-123", Base::Dec), "−123");
    }
}
