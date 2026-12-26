//! A page is groups of rows; every row has a fixed height, so that the page can
//! be drawn, walked with the keyboard and scrolled to a row by the same sums.

use iced::{
    Alignment, Background, Border, Color, ContentFit, Element, Length, Padding,
    widget::{Space, canvas, column, container, image, mouse_area, row, stack, svg, text},
};
use nexus_ui::{
    Kind, Ui,
    anim_icon::{self, Icon, Motion},
    bold, glyph,
};

/// The id of the field that filters the shortcuts.
pub const FILTER: &str = "settings-filter";

/// What a person did to a row.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Value {
    /// The switch.
    Flip,
    /// The slider.
    Number(u32),
    /// A choice, a swatch, a picture or a screen, by place.
    Pick(usize),
    /// A button, by place.
    Press(usize),
    /// Open the list of a long choice.
    List,
    /// A screen was let go here, in desktop pixels: which, and its corner.
    Dropped(usize, i32, i32),
    /// An arrow key moves the chosen screen this far.
    Nudge(i32, i32),
    /// The button went down on a row that can be dragged.
    Point(i32, i32),
    /// It was let go there.
    Drop,
    /// What was typed into a row's field.
    Typed(Words),
}

/// Typed words, kept small so that [`Value`] stays `Copy`.
#[derive(Clone, Copy, PartialEq)]
pub struct Words {
    bytes: [u8; 40],
    len: u8,
}

impl Words {
    pub fn new(text: &str) -> Self {
        let mut w = Self {
            bytes: [0; 40],
            len: 0,
        };
        for c in text.chars() {
            let at = usize::from(w.len);
            if at + c.len_utf8() > w.bytes.len() {
                break;
            }
            c.encode_utf8(&mut w.bytes[at..]);
            w.len += c.len_utf8() as u8;
        }
        w
    }

    pub fn as_str(&self) -> &str {
        std::str::from_utf8(&self.bytes[..usize::from(self.len)]).unwrap_or_default()
    }
}

impl std::fmt::Debug for Words {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.as_str().fmt(f)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Wall {
    pub name: String,
    pub picture: Option<image::Handle>,
}

/// One screen in the drawing of the desktop, in desktop pixels.
#[derive(Debug, Clone, PartialEq)]
pub struct Screen {
    pub name: String,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    /// Its wallpaper, small.
    pub picture: Option<image::Handle>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Control {
    Toggle(bool),
    Slider {
        value: u32,
        min: u32,
        max: u32,
        step: u32,
        shown: String,
    },
    Choice {
        options: Vec<String>,
        selected: Option<usize>,
    },
    Buttons(Vec<String>),
    Info(String),
    /// A row that is only pressed, such as a network in a list.
    Open(String),
    Swatches {
        colours: Vec<(u32, &'static str)>,
        selected: Option<usize>,
    },
    Walls {
        items: Vec<Wall>,
        selected: Option<usize>,
    },
    Layout {
        screens: Vec<Screen>,
        selected: usize,
    },
    /// A level from 0 to 100.
    Meter(u32),
    /// Upright bars against `top`, with labels spread evenly below.
    Bars {
        values: Vec<u32>,
        labels: Vec<String>,
        top: u32,
    },
    /// A line or two of text, such as a point of "What's new".
    Note(String),
    /// A small title among the rows.
    Heading,
    /// A field that filters the rows below it.
    Field(String),
    /// What a shortcut does, and its keys.
    Keys(String),
    /// A large card on the home page: what it says and a line about it.
    Tile {
        value: String,
        words: String,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub id: String,
    pub name: String,
    pub help: String,
    pub control: Control,
    pub enabled: bool,
    /// A list that opens, however short it is.
    pub dropdown: bool,
    /// Large rows and tiles have a moving picture.
    pub icon: Option<Icon>,
    /// A still picture before the name.
    pub badge: Option<Badge>,
    /// Its first button is the one thing to press on the page.
    pub main: bool,
    /// Can be dragged onto another such row.
    pub movable: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Badge {
    /// The sign of NexusOS.
    Sign,
    /// A first letter in a circle.
    Letter(char),
}

impl Row {
    pub fn new(id: impl Into<String>, name: impl Into<String>, control: Control) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            help: String::new(),
            control,
            enabled: true,
            dropdown: false,
            icon: None,
            badge: None,
            main: false,
            movable: false,
        }
    }

    pub fn main(mut self, main: bool) -> Self {
        self.main = main;
        self
    }

    pub fn badge(mut self, badge: Badge) -> Self {
        self.badge = Some(badge);
        self
    }

    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn help(mut self, help: impl Into<String>) -> Self {
        self.help = help.into();
        self
    }

    pub fn toggle(id: impl Into<String>, name: impl Into<String>, on: bool) -> Self {
        Self::new(id, name, Control::Toggle(on))
    }

    pub fn slider(
        id: impl Into<String>,
        name: impl Into<String>,
        value: u32,
        min: u32,
        max: u32,
        step: u32,
        unit: &str,
    ) -> Self {
        Self::new(
            id,
            name,
            Control::Slider {
                value: value.clamp(min, max),
                min,
                max,
                step,
                shown: format!("{value}{unit}"),
            },
        )
    }

    pub fn choice(
        id: impl Into<String>,
        name: impl Into<String>,
        options: &[&str],
        selected: usize,
    ) -> Self {
        Self::new(
            id,
            name,
            Control::Choice {
                options: options.iter().map(|o| (*o).to_owned()).collect(),
                selected: Some(selected),
            },
        )
    }

    pub fn list(
        id: impl Into<String>,
        name: impl Into<String>,
        options: Vec<String>,
        selected: Option<usize>,
    ) -> Self {
        let mut row = Self::new(id, name, Control::Choice { options, selected });
        row.dropdown = true;
        row
    }

    pub fn info(id: impl Into<String>, name: impl Into<String>, words: impl Into<String>) -> Self {
        Self::new(id, name, Control::Info(words.into()))
    }

    pub fn button(id: impl Into<String>, name: impl Into<String>, label: &str) -> Self {
        Self::new(id, name, Control::Buttons(vec![label.to_owned()]))
    }

    /// Short lists are shown side by side.
    pub fn segmented(&self) -> bool {
        !self.dropdown
            && matches!(&self.control, Control::Choice { options, .. }
            if options.len() <= 4 && options.iter().map(|o| o.chars().count()).sum::<usize>() <= 28)
    }

    /// Whether the keyboard can do something with it.
    pub fn focusable(&self) -> bool {
        self.enabled
            && !matches!(
                self.control,
                Control::Info(_)
                    | Control::Meter(_)
                    | Control::Bars { .. }
                    | Control::Note(_)
                    | Control::Heading
            )
    }

    /// Height when the row is `width` wide.
    pub fn height(&self, width: f32) -> f32 {
        match &self.control {
            Control::Swatches { colours, .. } => {
                let across = (((width - 32.0 + DOT_GAP) / (DOT + DOT_GAP)) as usize).max(1);
                56.0 + colours.len().div_ceil(across) as f32 * (DOT + DOT_GAP)
            }
            Control::Walls { items, .. } => {
                let (columns, tile) = wall_grid(width);
                let rows = items.len().div_ceil(columns) as f32;
                44.0 + rows * (tile * 0.625 + 30.0)
            }
            Control::Layout { .. } => crate::arrange::HEIGHT + 56.0,
            Control::Tile { .. } => TILE,
            Control::Note(words) => note_height(words, width),
            Control::Heading => 34.0,
            Control::Bars { .. } => BARS + 68.0,
            _ if self.icon.is_some() && !matches!(self.control, Control::Open(_)) => 78.0,
            _ if self.icon.is_some() => 66.0,
            _ => 60.0,
        }
    }

    /// What the keyboard's Left and Right do.
    pub fn step(&self, by: i32) -> Option<Value> {
        match &self.control {
            Control::Slider {
                value,
                min,
                max,
                step,
                ..
            } => {
                let next = (i64::from(*value) + i64::from(by) * i64::from(*step))
                    .clamp(i64::from(*min), i64::from(*max)) as u32;
                (next != *value).then_some(Value::Number(next))
            }
            Control::Choice { options, selected } => {
                at(options.len(), *selected, by).map(Value::Pick)
            }
            Control::Swatches { colours, selected } => {
                at(colours.len(), *selected, by).map(Value::Pick)
            }
            Control::Walls { items, selected } => at(items.len(), *selected, by).map(Value::Pick),
            _ => None,
        }
    }

    /// What Enter and Space do; `sub` is the button with the keyboard.
    pub fn activate(&self, sub: usize) -> Option<Value> {
        match &self.control {
            Control::Toggle(_) => Some(Value::Flip),
            Control::Choice { .. } if !self.segmented() => Some(Value::List),
            Control::Choice { options, selected } => Some(Value::Pick(
                (selected.map_or(0, |s| s + 1)) % options.len().max(1),
            )),
            Control::Buttons(labels) => Some(Value::Press(sub.min(labels.len().saturating_sub(1)))),
            Control::Open(_) | Control::Tile { .. } | Control::Field(_) | Control::Keys(_) => {
                Some(Value::Press(0))
            }
            _ => None,
        }
    }

    /// What the tests read.
    pub fn shown(&self) -> String {
        match &self.control {
            Control::Toggle(on) => if *on { "on" } else { "off" }.into(),
            Control::Slider { value, .. } => value.to_string(),
            Control::Choice { options, selected } => selected
                .and_then(|s| options.get(s))
                .cloned()
                .unwrap_or_default(),
            Control::Buttons(l) => l.join("|"),
            Control::Info(w) | Control::Open(w) => w.clone(),
            Control::Swatches { colours, selected } => selected
                .and_then(|s| colours.get(s))
                .map(|c| c.1.to_owned())
                .unwrap_or_default(),
            Control::Walls { items, selected } => selected
                .and_then(|s| items.get(s))
                .map(|w| w.name.clone())
                .unwrap_or_default(),
            Control::Layout { screens, selected } => screens
                .iter()
                .enumerate()
                .map(|(i, s)| {
                    format!(
                        "{}{}@{},{}",
                        if i == *selected { "*" } else { "" },
                        s.name,
                        s.x,
                        s.y
                    )
                })
                .collect::<Vec<_>>()
                .join(" "),
            Control::Meter(v) => v.to_string(),
            Control::Bars { values, .. } => values
                .iter()
                .map(u32::to_string)
                .collect::<Vec<_>>()
                .join(" "),
            Control::Note(w) => w.clone(),
            Control::Heading => self.name.clone(),
            Control::Field(w) | Control::Keys(w) => w.clone(),
            Control::Tile { value, words } => format!("{value}|{words}"),
        }
    }
}

/// Lines of 13-point text need about this much room; a little generous, so
/// that no word is cut off.
fn note_height(words: &str, width: f32) -> f32 {
    let per_line = ((width - 40.0) / 7.2).max(20.0) as usize;
    let lines = words.chars().count().div_ceil(per_line).max(1);
    lines as f32 * 18.0 + 10.0
}

fn at(len: usize, selected: Option<usize>, by: i32) -> Option<usize> {
    let now = selected.unwrap_or(0);
    let next = (now as i64 + i64::from(by)).clamp(0, len.saturating_sub(1) as i64) as usize;
    (len > 0 && Some(next) != selected).then_some(next)
}

/// Columns of wallpaper tiles and the width of one, inside a row `width` wide.
pub fn wall_grid(width: f32) -> (usize, f32) {
    let inner = width - 32.0;
    let columns = (((inner + 12.0) / 150.0) as usize).max(2);
    (
        columns,
        (inner - 12.0 * (columns - 1) as f32) / columns as f32,
    )
}

#[derive(Debug, Clone, PartialEq)]
pub struct Group {
    pub title: String,
    pub rows: Vec<Row>,
    /// Tiles beside each other in place of rows below each other.
    pub tiles: bool,
}

pub fn group(title: impl Into<String>, rows: Vec<Row>) -> Group {
    Group {
        title: title.into(),
        rows,
        tiles: false,
    }
}

pub const PAGE_TOP: f32 = 16.0;
pub const HEADING: f32 = 48.0;
pub const GROUP_TITLE: f32 = 32.0;
pub const GROUP_GAP: f32 = 16.0;
pub const ROW_GAP: f32 = 4.0;
pub const TILE: f32 = 118.0;
pub const TILE_GAP: f32 = 8.0;

/// Tiles beside each other in a page `width` wide.
pub fn tile_columns(width: f32) -> usize {
    if width >= 560.0 { 4 } else { 2 }
}

/// Where a row lies on the page, measured from the top left of the column.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Place {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

/// Where each row lies, in the order drawn; `head` is the height of what is
/// above the first.
pub fn offsets(groups: &[Group], width: f32, head: f32) -> Vec<Place> {
    let mut y = PAGE_TOP + HEADING + head;
    let mut out = Vec::new();
    for g in groups.iter().filter(|g| !g.rows.is_empty()) {
        if !g.title.is_empty() {
            y += GROUP_TITLE;
        }
        if g.tiles {
            let columns = tile_columns(width);
            let w = (width - TILE_GAP * (columns - 1) as f32) / columns as f32;
            for i in 0..g.rows.len() {
                out.push(Place {
                    x: (i % columns) as f32 * (w + TILE_GAP),
                    y: y + (i / columns) as f32 * (TILE + TILE_GAP),
                    w,
                    h: TILE,
                });
            }
            let lines = g.rows.len().div_ceil(columns) as f32;
            y += lines * (TILE + TILE_GAP) - TILE_GAP + GROUP_GAP;
            continue;
        }
        for r in &g.rows {
            let h = r.height(width);
            out.push(Place {
                x: 0.0,
                y,
                w: width,
                h,
            });
            y += h + ROW_GAP;
        }
        y += GROUP_GAP - ROW_GAP;
    }
    out
}

/// A large card of the home page.
pub fn tile<'a, M: Clone + 'a>(
    ui: Ui,
    r: &'a Row,
    width: f32,
    focused: bool,
    motion: &Motion,
    open: M,
) -> Element<'a, M> {
    let (value, words) = match &r.control {
        Control::Tile { value, words } => (value.as_str(), words.as_str()),
        _ => ("", ""),
    };
    let line = |t: &'a str| text(t).wrapping(text::Wrapping::None);
    let mut content = column![].spacing(3);
    if let Some(icon) = r.icon {
        content = content.push(anim_icon::view(icon, 40.0, &ui, motion));
    }
    content = content
        .push(line(value).size(14).font(bold()).color(ui.ink()))
        .push(line(words).size(12).color(ui.mute()));
    let (fill, ring) = (ui.panel_fill(), ui.accent());
    let card = container(content)
        .width(width)
        .height(TILE)
        .padding([12, 14])
        .clip(true)
        .style(move |_| container::Style {
            background: Some(Background::Color(fill)),
            border: Border {
                radius: 12.0.into(),
                width: if focused { 2.0 } else { 0.0 },
                color: ring,
            },
            ..container::Style::default()
        });
    mouse_area(card).on_press(open).into()
}

fn name_block<'a, M: 'a>(ui: Ui, r: &'a Row) -> Element<'a, M> {
    let mut words = column![
        text(&r.name)
            .size(14)
            .color(if r.enabled { ui.ink() } else { ui.mute() })
            .wrapping(text::Wrapping::None)
    ]
    .spacing(2);
    if !r.help.is_empty() {
        words = words.push(
            text(&r.help)
                .size(12)
                .color(ui.mute())
                .wrapping(text::Wrapping::None),
        );
    }
    let words = container(words).width(Length::Fill).clip(true);
    let badge: Element<'a, M> = match r.badge {
        None => return words.into(),
        Some(Badge::Sign) => {
            let mark: &[u8] = if ui.dark {
                include_bytes!("../../../assets/logo/mark-on-dark.svg")
            } else {
                include_bytes!("../../../assets/logo/mark-on-light.svg")
            };
            svg(svg::Handle::from_memory(mark))
                .width(40)
                .height(40)
                .into()
        }
        Some(Badge::Letter(letter)) => {
            let (fill, ink) = (ui.accent(), ui.on_accent());
            container(text(letter.to_uppercase().to_string()).size(15).color(ink))
                .center_x(32)
                .center_y(32)
                .style(move |_| container::Style {
                    background: Some(fill.into()),
                    border: Border {
                        radius: 16.0.into(),
                        ..Border::default()
                    },
                    ..container::Style::default()
                })
                .into()
        }
    };
    row![badge, words]
        .spacing(12)
        .align_y(Alignment::Center)
        .into()
}

fn surface<'a, M: 'a>(
    ui: Ui,
    content: impl Into<Element<'a, M>>,
    height: f32,
    focused: bool,
) -> Element<'a, M> {
    let (fill, ring) = (ui.panel_fill(), ui.accent());
    // A menu opened by key appears at the row that has the keyboard.
    let content = if focused {
        nexus_ui::marks::focus(content)
    } else {
        content.into()
    };
    container(content)
        .width(Length::Fill)
        .height(height)
        .padding([0, 16])
        .align_y(Alignment::Center)
        .clip(true)
        .style(move |_| container::Style {
            background: Some(Background::Color(fill)),
            border: Border {
                radius: 10.0.into(),
                width: if focused { 2.0 } else { 0.0 },
                color: ring,
            },
            ..container::Style::default()
        })
        .into()
}

/// The height of the tallest bar.
const BARS: f32 = 72.0;

/// A colour to choose, and the room between two.
const DOT: f32 = 30.0;
const DOT_GAP: f32 = 14.0;

/// A swatch or tile outline.
fn outline(ui: Ui, on: bool) -> Border {
    Border {
        radius: 10.0.into(),
        width: if on { 3.0 } else { 0.0 },
        color: ui.ink(),
    }
}

/// Draw one row. `focus` is the sub control with the keyboard, when this row
/// has it.
pub fn draw<'a, M: Clone + 'a>(
    ui: Ui,
    r: &'a Row,
    width: f32,
    focus: Option<usize>,
    motion: &Motion,
    act: impl Fn(Value) -> M + Clone + 'a,
) -> Element<'a, M> {
    let height = r.height(width);
    let on = r.enabled;
    let focused = focus.is_some();
    let message = |v: Value| on.then(|| act(v));
    let beside = |control: Element<'a, M>| -> Element<'a, M> {
        surface(
            ui,
            row![name_block(ui, r), control]
                .spacing(12)
                .align_y(Alignment::Center),
            height,
            focused,
        )
    };
    match &r.control {
        Control::Toggle(state) => beside(ui.toggle(*state, message(Value::Flip), false).into()),
        Control::Slider {
            value,
            min,
            max,
            step,
            shown,
        } => {
            let change = act.clone();
            let slide: Element<'a, M> = if on {
                ui.slider(*min..=*max, *value, move |v| change(Value::Number(v)))
                    .step(*step)
                    .width((width * 0.34).clamp(140.0, 260.0))
                    .into()
            } else {
                Space::new().into()
            };
            beside(
                row![
                    slide,
                    container(text(shown).size(13).color(ui.mute()))
                        .width(58)
                        .align_x(Alignment::End)
                ]
                .spacing(10)
                .align_y(Alignment::Center)
                .into(),
            )
        }
        Control::Choice { options, selected } if r.segmented() => {
            let labels: Vec<&str> = options.iter().map(String::as_str).collect();
            let pick = act.clone();
            beside(ui.segmented(
                &labels,
                selected.unwrap_or(usize::MAX),
                move |i| pick(Value::Pick(i)),
                None,
            ))
        }
        Control::Choice { options, selected } => {
            let shown = selected
                .and_then(|s| options.get(s))
                .map_or("Choose", String::as_str);
            let label = if shown.chars().count() > 34 {
                format!("{}\u{2026}", shown.chars().take(33).collect::<String>())
            } else {
                shown.to_owned()
            };
            beside(
                ui.button(
                    format!("{label}  \u{25be}"),
                    Kind::Plain,
                    message(Value::List),
                    false,
                )
                .into(),
            )
        }
        // Taken at the row, let go over another: the buttons keep their own
        // clicks.
        Control::Buttons(labels) if r.movable => {
            let mut buttons = row![].spacing(6);
            for (i, label) in labels.iter().enumerate() {
                buttons = buttons.push(ui.button(
                    label.as_str(),
                    Kind::Plain,
                    message(Value::Press(i)),
                    focus == Some(i),
                ));
            }
            mouse_area(beside(buttons.into()))
                .on_press(act(Value::Point(0, 0)))
                .on_release(act(Value::Drop))
                .interaction(iced::mouse::Interaction::Grab)
                .into()
        }
        Control::Buttons(labels) => {
            let mut buttons = row![].spacing(8);
            for (i, label) in labels.iter().enumerate() {
                buttons = buttons.push(ui.button(
                    label.as_str(),
                    if r.main && i == 0 {
                        Kind::Solid
                    } else {
                        Kind::Plain
                    },
                    message(Value::Press(i)),
                    focus == Some(i) && labels.len() > 1,
                ));
            }
            match r.icon {
                // A large row: what there is to know, and what to do about it.
                Some(icon) => {
                    let mut words = column![
                        text(&r.name)
                            .size(20)
                            .font(bold())
                            .color(ui.ink())
                            .wrapping(text::Wrapping::None)
                    ]
                    .spacing(4);
                    if !r.help.is_empty() {
                        words = words.push(text(&r.help).size(12).color(ui.mute()));
                    }
                    surface(
                        ui,
                        row![
                            anim_icon::view(icon, 40.0, &ui, motion),
                            container(words).width(Length::Fill).clip(true),
                            buttons
                        ]
                        .spacing(14)
                        .align_y(Alignment::Center),
                        height,
                        focused,
                    )
                }
                None => beside(buttons.into()),
            }
        }
        Control::Info(words) if r.icon.is_some() => {
            let mut lines = column![text(&r.name).size(20).font(bold()).color(ui.ink())].spacing(4);
            if !r.help.is_empty() {
                lines = lines.push(text(&r.help).size(12).color(ui.mute()));
            }
            let picture = r
                .icon
                .map(|icon| anim_icon::view(icon, 40.0, &ui, motion));
            let mut line = row![].spacing(14).align_y(Alignment::Center);
            if let Some(p) = picture {
                line = line.push(p);
            }
            line = line.push(container(lines).width(Length::Fill).clip(true));
            line = line.push(text(words).size(13).color(ui.mute()));
            surface(ui, line, height, focused)
        }
        Control::Info(words) => beside(
            container(text(words).size(13).color(ui.mute()))
                .max_width((width * 0.62).max(200.0))
                .into(),
        ),
        Control::Open(words) => {
            let end = row![
                container(
                    text(words)
                        .size(13)
                        .color(ui.mute())
                        .wrapping(text::Wrapping::None)
                )
                .max_width((width * 0.34).max(80.0))
                .clip(true),
                glyph::line(glyph::CHEVRON_RIGHT, 16.0, ui.mute())
            ]
            .spacing(8)
            .align_y(Alignment::Center);
            let content: Element<'a, M> = match r.icon {
                Some(icon) => surface(
                    ui,
                    row![
                        anim_icon::view(icon, 36.0, &ui, motion),
                        name_block(ui, r),
                        end
                    ]
                    .spacing(14)
                    .align_y(Alignment::Center),
                    height,
                    focused,
                ),
                None => beside(end.into()),
            };
            mouse_area(content).on_press(act(Value::Press(0))).into()
        }
        Control::Field(value) => {
            let typed = act.clone();
            surface(
                ui,
                ui.text_field(&r.name, value)
                    .id(FILTER)
                    .on_input(move |v| typed(Value::Typed(Words::new(&v)))),
                height,
                focused,
            )
        }
        Control::Keys(keys) => mouse_area(beside(
            container(text(keys).size(13).color(ui.mute()))
                .max_width((width * 0.55).max(180.0))
                .into(),
        ))
        .on_press(act(Value::Press(0)))
        .into(),
        Control::Tile { .. } => tile(ui, r, width, focused, motion, act(Value::Press(0))),
        Control::Swatches { colours, selected } => {
            let mut dots = row![].spacing(DOT_GAP);
            for (i, (rgb, _)) in colours.iter().enumerate() {
                let fill = Color::from_rgb8((rgb >> 16) as u8, (rgb >> 8) as u8, *rgb as u8);
                let chosen = *selected == Some(i);
                let ink = ui.ink();
                let dot =
                    container(Space::new().width(DOT).height(DOT)).style(move |_| container::Style {
                        background: Some(fill.into()),
                        border: Border {
                            radius: (DOT / 2.0).into(),
                            width: if chosen { 3.0 } else { 0.0 },
                            color: ink,
                        },
                        ..container::Style::default()
                    });
                dots = dots.push(mouse_area(dot).on_press(act(Value::Pick(i))));
            }
            surface(
                ui,
                column![
                    text(&r.name).size(14).color(ui.ink()),
                    dots.wrap().vertical_spacing(DOT_GAP)
                ]
                .spacing(12),
                height,
                focused,
            )
        }
        Control::Walls { items, selected } => {
            let (columns, tile) = wall_grid(width);
            let mut grid = column![].spacing(8);
            for (line, chunk) in items.chunks(columns).enumerate() {
                let mut across = row![].spacing(12);
                for (i, wall) in chunk.iter().enumerate() {
                    let i = line * columns + i;
                    let picture: Element<'a, M> = match &wall.picture {
                        Some(handle) => image(handle.clone())
                            .content_fit(ContentFit::Cover)
                            .width(tile)
                            .height(tile * 0.625)
                            .into(),
                        None => Space::new().width(tile).height(tile * 0.625).into(),
                    };
                    let border = outline(ui, *selected == Some(i));
                    let framed = stack![
                        picture,
                        container(Space::new().width(tile).height(tile * 0.625)).style(move |_| {
                            container::Style {
                                border,
                                ..container::Style::default()
                            }
                        })
                    ];
                    let cell = column![
                        framed,
                        container(
                            text(&wall.name)
                                .size(12)
                                .color(ui.mute())
                                .wrapping(text::Wrapping::None)
                        )
                        .width(tile)
                        .height(18)
                        .clip(true)
                    ]
                    .spacing(4);
                    across = across.push(mouse_area(cell).on_press(act(Value::Pick(i))));
                }
                grid = grid.push(across);
            }
            surface(
                ui,
                column![text(&r.name).size(14).color(ui.ink()), grid].spacing(10),
                height,
                focused,
            )
        }
        Control::Layout { screens, selected } => {
            let picture = canvas::Canvas::new(crate::arrange::Picture {
                screens,
                selected: *selected,
                ui,
                act: Box::new(act),
            })
            .width(Length::Fill)
            .height(crate::arrange::HEIGHT);
            surface(
                ui,
                column![text(&r.help).size(12).color(ui.mute()), picture].spacing(10),
                height,
                focused,
            )
        }
        Control::Note(words) => container(text(words).size(13).color(ui.ink()))
            .width(Length::Fill)
            .height(height)
            .padding([4, 16])
            .clip(true)
            .into(),
        Control::Heading => container(text(&r.name).size(14).font(bold()).color(ui.ink()))
            .width(Length::Fill)
            .height(height)
            .padding([0, 16])
            .align_y(Alignment::End)
            .clip(true)
            .into(),
        Control::Bars {
            values,
            labels,
            top,
        } => {
            let (fill, rest) = (ui.accent(), ui.line());
            let mut bars = row![].spacing(4).align_y(Alignment::End);
            for &v in values {
                let part = v.min(*top) as f32 / (*top).max(1) as f32;
                // Nothing is a thin line, so that the places can be seen.
                let (high, colour) = if v == 0 {
                    (2.0, rest)
                } else {
                    ((BARS * part).max(4.0), fill)
                };
                bars = bars.push(
                    container(Space::new().width(Length::Fill).height(high)).style(move |_| {
                        container::Style {
                            background: Some(colour.into()),
                            border: Border {
                                radius: 3.0.into(),
                                ..Border::default()
                            },
                            ..container::Style::default()
                        }
                    }),
                );
            }
            let mut under = row![].spacing(4);
            for label in labels {
                under = under.push(
                    container(text(label).size(11).color(ui.mute()))
                        .width(Length::Fill)
                        .align_x(if labels.len() == values.len() {
                            Alignment::Center
                        } else {
                            Alignment::Start
                        }),
                );
            }
            surface(
                ui,
                column![
                    text(&r.name).size(14).color(ui.ink()),
                    container(bars).height(BARS).align_y(Alignment::End),
                    under
                ]
                .spacing(8),
                height,
                focused,
            )
        }
        Control::Meter(level) => {
            let full = (width * 0.34).clamp(140.0, 260.0);
            let (fill, rest) = (ui.accent(), ui.line());
            let bar = |w: f32, colour: Color| {
                container(Space::new().width(w).height(8)).style(move |_| container::Style {
                    background: Some(colour.into()),
                    border: Border {
                        radius: 4.0.into(),
                        ..Border::default()
                    },
                    ..container::Style::default()
                })
            };
            let lit = full * (*level).min(100) as f32 / 100.0;
            beside(
                container(stack![bar(full, rest), bar(lit, fill)])
                    .padding(Padding::ZERO.right(68))
                    .into(),
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_step_and_activate_each_control() {
        let s = Row::slider("v", "Volume", 98, 0, 100, 5, "%");
        assert_eq!(s.step(1), Some(Value::Number(100)));
        assert_eq!(s.step(-1), Some(Value::Number(93)));
        let c = Row::choice("m", "Mode", &["A", "B"], 1);
        assert_eq!(c.step(1), None);
        assert_eq!(c.step(-1), Some(Value::Pick(0)));
        assert_eq!(c.activate(0), Some(Value::Pick(0)));
        assert_eq!(Row::toggle("t", "T", true).activate(0), Some(Value::Flip));
        assert!(!Row::info("i", "I", "x").focusable());
        let mut off = Row::toggle("t", "T", true);
        off.enabled = false;
        assert!(!off.focusable());
    }

    #[test]
    fn rows_are_placed_below_each_other() {
        let groups = vec![
            group(
                "A",
                vec![Row::toggle("a", "a", true), Row::toggle("b", "b", true)],
            ),
            group("Empty", vec![]),
            group("", vec![Row::toggle("c", "c", true)]),
        ];
        let o: Vec<(f32, f32)> = offsets(&groups, 700.0, 0.0)
            .iter()
            .map(|p| (p.y, p.h))
            .collect();
        assert_eq!(o.len(), 3);
        assert_eq!(o[1].0, o[0].0 + 64.0);
        assert_eq!(o[2].0, o[1].0 + 60.0 + GROUP_GAP);
    }
}
