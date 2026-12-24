//! Calculator views: title tabs, keypad, display, and per-mode page routing.

mod convert;
mod date;
mod graph;
mod history;
mod money;
mod programmer;

use crate::app::{Calculator, Msg, WIDE};
use iced::{
    Alignment, Element, Length, Padding, Size,
    widget::{Space, column, container, mouse_area, row, text},
};
use nexus_app::{Cx, Ui};
use nexus_calc::model::{CURRENCY_CATEGORY, Mode, Press};
use shell_core::calc::prog::Base;
use shell_core::calc::{Angle, Grouping};

const HISTORY: f32 = 210.0;
const GAP: f32 = 4.0;
/// Below this height the programmer page is packed closer.
const SHORT: f32 = 540.0;
/// The line above, the gap and a short window's number, with room to spare.
const SHORT_DISPLAY: f32 = 80.0;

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

fn tab_pill<'a>(ui: Ui, label: String, on: bool, msg: Msg) -> Element<'a, Msg> {
    let b = ui
        .tile_button(
            container(
                text(label)
                    .size(13)
                    .color(if on { ui.ink() } else { ui.mute() }),
            )
            .center_y(Length::Fill)
            .padding([0, 10]),
            Some(msg),
            false,
            false,
        )
        .height(30);
    if on { ui.well(b, 8.0).into() } else { b.into() }
}

/// Title-bar mode tabs: all 7 when wide, first 5 + overflow at 680/640, single menu when narrow.
pub fn title_bar<'a>(app: &Calculator, cx: &Cx<Msg>) -> Element<'a, Msg> {
    let ui = cx.ui;
    let width = cx.size.width;
    let mode = app.calc.mode;
    let mut bar = row![].spacing(2).align_y(Alignment::Center);
    if width >= 780.0 {
        for m in Mode::ALL {
            bar = bar.push(tab_pill(ui, m.name().into(), m == mode, Msg::Mode(m)));
        }
    } else if width >= 540.0 {
        for m in &Mode::ALL[..5] {
            bar = bar.push(tab_pill(ui, m.name().into(), *m == mode, Msg::Mode(*m)));
        }
        let extra = matches!(mode, Mode::Money | Mode::Graph);
        let label = if extra {
            format!("{}  \u{25be}", mode.name())
        } else {
            "More  \u{25be}".into()
        };
        bar = bar.push(tab_pill(ui, label, extra, Msg::MoreModeMenu));
    } else {
        let label = format!("{}  \u{25be}", mode.name());
        bar = bar.push(tab_pill(ui, label, true, Msg::ModeMenu));
    }
    bar.into()
}

impl Calculator {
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
            Mode::Scientific => self.scientific_keys(digit, point, equals, clear, ce, back, sign),
            Mode::Programmer => self.programmer_keys(digit, equals, clear, ce, back, sign),
            Mode::Convert => vec![
                vec![digit("7"), digit("8"), digit("9"), back()],
                vec![digit("4"), digit("5"), digit("6"), clear()],
                vec![digit("1"), digit("2"), digit("3"), ce()],
                vec![sign(), digit("0"), point(), button("⇅", Msg::Swap, Look::Sign)],
            ],
            Mode::Date | Mode::Money | Mode::Graph => Vec::new(),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn scientific_keys(
        &self,
        digit: impl Fn(&str) -> Button,
        point: impl Fn() -> Button,
        equals: impl Fn() -> Button,
        clear: impl Fn() -> Button,
        ce: impl Fn() -> Button,
        back: impl Fn() -> Button,
        sign: impl Fn() -> Button,
    ) -> Vec<Vec<Button>> {
        let c = &self.calc;
        let inv = c.inverse;
        let angle = match c.angle {
            Angle::Degrees => "DEG",
            Angle::Radians => "RAD",
        };
        let trig = |name: &str| {
            let f = if inv { format!("a{name}") } else { name.into() };
            let label = if inv { format!("{name}⁻¹") } else { name.into() };
            put(&label, &format!("{f}("))
        };
        let mut second = act("inv", Press::Inverse, Look::Quiet);
        second.on = inv;
        vec![
            vec![second, act(angle, Press::ToggleAngle, Look::Quiet), trig("sin"), trig("cos"), trig("tan")],
            vec![
                if inv { put("eˣ", "exp(") } else { put("ln", "ln(") },
                if inv { put("10ˣ", "10^(") } else { put("log", "log(") },
                if inv { put("log₂", "log2(") } else { put("eˣ", "e^(") },
                put("π", "π"),
                put("e", "e"),
            ],
            vec![
                if inv { put("x³", "³") } else { put("x²", "²") },
                put("xʸ", "^"),
                if inv { put("∛", "cbrt(") } else { put("√", "√(") },
                put("n!", "!"),
                put("1/x", "1÷("),
            ],
            vec![put("(", "("), put(")", ")"), put("mod", " mod "), put("%", "%"), put("÷", "÷")],
            vec![digit("7"), digit("8"), digit("9"), back(), put("×", "×")],
            vec![digit("4"), digit("5"), digit("6"), ce(), put("−", "−")],
            vec![digit("1"), digit("2"), digit("3"), clear(), put("+", "+")],
            vec![sign(), digit("0"), point(), equals()],
        ]
    }

    fn programmer_keys(
        &self,
        digit: impl Fn(&str) -> Button,
        equals: impl Fn() -> Button,
        clear: impl Fn() -> Button,
        ce: impl Fn() -> Button,
        back: impl Fn() -> Button,
        sign: impl Fn() -> Button,
    ) -> Vec<Vec<Button>> {
        let radix = self.calc.base.radix();
        let d = |d: &str| {
            let mut b = put(d, d);
            b.look = Look::Number;
            b.live = u32::from_str_radix(d, 16).is_ok_and(|v| v < radix);
            b
        };
        let op = |label: &str| put(label, &format!(" {label} "));
        vec![
            vec![op("AND"), op("OR"), op("XOR"), put("NOT", "NOT "), op("<<"), op(">>")],
            vec![d("A"), d("B"), put("(", "("), put(")", ")"), op("mod"), put("÷", "÷")],
            vec![d("C"), d("D"), digit("7"), digit("8"), digit("9"), put("×", "×")],
            vec![d("E"), d("F"), digit("4"), digit("5"), digit("6"), put("−", "−")],
            vec![clear(), back(), digit("1"), digit("2"), digit("3"), put("+", "+")],
            vec![ce(), sign(), d("0"), equals()],
        ]
    }

    pub fn controls(&self, size: Size) -> Vec<Msg> {
        let mut all = Vec::new();
        match self.calc.mode {
            Mode::Programmer => {
                all.extend([8, 16, 32, 64].map(Msg::Word));
                all.extend(Base::ALL.map(Msg::Base));
                all.extend((0..self.calc.word.0).rev().map(Msg::Bit));
            }
            Mode::Convert => {
                if size.width >= WIDE {
                    all.extend((0..=CURRENCY_CATEGORY).map(Msg::Category));
                } else {
                    all.push(Msg::PickCategory);
                }
                if !self.calc.is_currency() || self.calc.currency.table.is_some() {
                    all.extend([Msg::PickUnit(true), Msg::PickUnit(false)]);
                }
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

    pub fn draw_keys<'a>(&self, ui: Ui, first: usize, max: f32) -> Element<'a, Msg> {
        let mut index = first;
        let mut grid = column![].spacing(GAP);
        for keys in self.keys() {
            let quiet = keys.iter().all(|b| b.look == Look::Quiet);
            let mut line = row![].spacing(GAP);
            let wide = keys.len() < 6 && keys.iter().any(|b| b.look == Look::Equals);
            let columns = keys.len();
            for b in keys {
                let ring = b.live && self.ring == Some(index);
                index += usize::from(b.live);
                line = line.push(self.key_cell(b, ui, ring, wide, columns));
            }
            let height = if quiet { Length::Fixed(30.0) } else { Length::Fill };
            grid = grid.push(line.height(height));
        }
        container(grid).max_height(max).into()
    }

    fn key_cell<'a>(
        &self,
        b: Button,
        ui: Ui,
        ring: bool,
        wide: bool,
        columns: usize,
    ) -> Element<'a, Msg> {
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
            })
            .into()
    }

    pub fn sum_line<'a>(&self, ui: Ui, width: f32, short: bool) -> Element<'a, Msg> {
        let c = &self.calc;
        let chars = &c.entry.chars;
        if chars.is_empty() {
            // No caret beside the resting 0: it would read as something typed.
            let size = number_size(1, short);
            return text("0").size(size).color(ui.mute()).into();
        }
        let size = number_size(chars.len(), short);
        let apart = group_positions(chars, c.mode != Mode::Programmer, &c.style);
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

    fn display<'a>(
        &self,
        ui: Ui,
        width: f32,
        height: Length,
        short: bool,
    ) -> Element<'a, Msg> {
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
        let mem_badge = c
            .memory
            .as_ref()
            .filter(|_| matches!(c.mode, Mode::Standard | Mode::Scientific))
            .map(|v| format!("M {}", clipped(&v.show(&c.style).replace('-', "−"), 14)))
            .unwrap_or_default();
        let top = row![
            text(mem_badge).size(12).color(ui.mute()),
            Space::new().width(Length::Fill),
            text(above).size(16).color(colour),
        ]
        .align_y(Alignment::Center);
        let main: Element<'a, Msg> = match &c.done {
            Some((_, v)) => {
                let shown = v.show(&c.style).replace('-', "−");
                let size = number_size(shown.chars().count(), short);
                let (alpha, rise) = self
                    .appear
                    .map_or((1.0, 0.0), |a| (a.alpha(), a.rise()));
                let answer = text(shown).size(size).color(ui.faded(alpha).ink());
                container(answer)
                    .padding(Padding::ZERO.top(rise))
                    .into()
            }
            None => self.sum_line(ui, width, short),
        };
        let shown = column![top, main].spacing(4).align_x(Alignment::End);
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

    fn programmer_page<'a>(&self, ui: Ui, room: f32, short: bool) -> Element<'a, Msg> {
        let first = 8 + self.calc.word.0 as usize;
        let keys = container(self.draw_keys(ui, first, 280.0));
        let (display, keys) = if short {
            let keys = keys.height(Length::Fill).align_y(Alignment::End);
            (Length::Fixed(SHORT_DISPLAY), keys)
        } else {
            (Length::Fill, keys.height(Length::FillPortion(3)))
        };
        column![
            self.display(ui, room - 16.0, display, short),
            programmer::view(self, ui, room, short),
            keys,
        ]
        .spacing(if short { 4 } else { 8 })
        .into()
    }

    pub fn page<'a>(&'a self, cx: &'a Cx<Msg>) -> Element<'a, Msg> {
        let ui = cx.ui;
        let size = cx.size;
        let pad = Padding {
            top: 0.0,
            right: 12.0,
            bottom: 12.0,
            left: 12.0,
        };
        if self.history_open {
            return history::view(self, ui);
        }
        match self.calc.mode {
            Mode::Date => date::view(self, ui),
            Mode::Money => money::view(self, ui),
            Mode::Graph => graph::view(self, ui),
            Mode::Convert => convert::page(self, cx, pad),
            mode => {
                let beside = self.beside(size.width);
                let room = if beside { size.width - HISTORY } else { size.width } - 24.0;
                let main: Element<'a, Msg> = if mode == Mode::Programmer {
                    self.programmer_page(ui, room, size.height < SHORT)
                } else {
                    column![
                        self.display(ui, room - 16.0, Length::FillPortion(2), size.height < SHORT),
                        container(self.draw_keys(ui, 0, f32::INFINITY))
                            .height(Length::FillPortion(7)),
                    ]
                    .spacing(8)
                    .into()
                };
                let main = container(main).padding(pad).width(Length::Fill);
                if beside {
                    let side = container(history::view(self, ui)).width(HISTORY).style(move |_| {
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

/// The size of the big number: smaller for long ones and in short windows.
fn number_size(chars: usize, short: bool) -> f32 {
    match (short, chars) {
        (false, 0..=14) => 44.0,
        (false, 15..=22) => 32.0,
        (false, 23..=60) => 24.0,
        (true, 0..=20) => 30.0,
        (true, 21..=28) => 22.0,
        _ => 16.0,
    }
}

fn group_positions(chars: &[char], plain: bool, style: &shell_core::calc::Style) -> Vec<bool> {
    let mut apart = vec![false; chars.len()];
    let active = plain && style.grouping != Grouping::None;
    let mut i = 0;
    while active && i < chars.len() {
        let start = i;
        while i < chars.len() && chars[i].is_ascii_digit() {
            i += 1;
        }
        let after_point = start > 0 && matches!(chars[start - 1], '.' | ',');
        if i > start && !after_point {
            let digits: String = chars[start..i].iter().collect();
            let mut at = start;
            for g in style.group(&digits).split(style.separator()) {
                if at > start {
                    apart[at] = true;
                }
                at += g.len();
            }
        }
        i += usize::from(i == start);
    }
    apart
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

pub fn clipped(s: &str, max: usize) -> String {
    let n = s.chars().count();
    if n <= max {
        return s.to_owned();
    }
    let tail: String = s.chars().skip(n - max + 1).collect();
    format!("…{tail}")
}
