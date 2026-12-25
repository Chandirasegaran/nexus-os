//! The app tray in the top bar: what `nexus-tray` found, drawn. Decisions and
//! limits are in `docs/tray.md`.

use crate::{
    app::{Data, Message},
    effect::Effect,
    ext::{self, Ext},
    flyouts::Kind,
};
use iced::{
    Alignment, Color, Element, Length, Padding,
    mouse::ScrollDelta,
    widget::{Space, Svg, container, image, mouse_area, row, stack, svg, text},
};
use nexus_config::Settings;
use nexus_tray::{
    Command, Entry, Event, Host, Icon, Item,
    icon::{WANTED, shrink},
    order::{self, Choice},
};
use nexus_ui::{Ui, glyph};
use std::collections::HashMap;

const ICON: f32 = 18.0;
const ROOM: f32 = 28.0;
/// Below the top bar: where a program may put a window of its own.
const BELOW: i32 = 40;
/// Programs remembered at most.
const KNOWN: usize = 200;

#[derive(Debug, Clone)]
pub enum Msg {
    /// The pointer came to an icon (output, key); `None` for the arrow.
    Enter(String, Option<String>),
    Leave,
    Press(String),
    Release(String, String),
    /// Right click.
    Menu(String, String),
    Middle(String),
    Scroll(String, ScrollDelta),
    More(String),
}

/// What the panels ask for.
#[derive(Debug, Clone)]
pub enum Act {
    /// A click on an item in the list behind the arrow.
    Open(String),
    Menu(String),
    /// A menu line.
    Click(String, i32),
    Sub(String, i32),
    /// Show this item on the bar from now on.
    Show(String),
}

/// A program's picture, ready to draw.
#[derive(Clone)]
pub enum Drawn {
    Svg {
        handle: svg::Handle,
        plain: bool,
    },
    Image(image::Handle),
    /// One shape in the ink of the bar, and of the panels.
    Shape(image::Handle, image::Handle),
}

fn inked(w: u32, h: u32, rgba: &[u8], ink: Color) -> image::Handle {
    let [r, g, b, _] = ink.into_rgba8();
    let pixels: Vec<u8> = rgba
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|p| [r, g, b, p[3]])
        .collect();
    image::Handle::from_rgba(w, h, pixels)
}

impl Drawn {
    pub fn new(icon: &Icon, ui: Ui) -> Self {
        match icon {
            Icon::Svg { data, plain } => Self::Svg {
                handle: svg::Handle::from_memory(data.as_ref().clone()),
                plain: *plain,
            },
            Icon::Pixels {
                width,
                height,
                rgba,
                plain,
            } => {
                let (w, h, small) = shrink(*width, *height, rgba, WANTED);
                if *plain {
                    Self::Shape(
                        inked(w, h, &small, ui.rail_ink()),
                        inked(w, h, &small, ui.ink()),
                    )
                } else {
                    Self::Image(image::Handle::from_rgba(w, h, small))
                }
            }
        }
    }

    pub fn view<'a>(&self, size: f32, ink: Color, on_bar: bool) -> Element<'a, Message> {
        let picture = |handle: &image::Handle| {
            image(handle.clone())
                .width(size)
                .height(size)
                .content_fit(iced::ContentFit::Contain)
                .into()
        };
        match self {
            Self::Svg { handle, plain } => {
                let plain = *plain;
                Svg::new(handle.clone())
                    .width(size)
                    .height(size)
                    .style(move |_, _| svg::Style {
                        color: plain.then_some(ink),
                    })
                    .into()
            }
            Self::Image(handle) => picture(handle),
            Self::Shape(bar, panel) => picture(if on_bar { bar } else { panel }),
        }
    }
}

/// The menu that is open.
pub struct Menu {
    pub key: String,
    /// `None`: the program did not answer.
    pub lines: Option<Vec<Entry>>,
    pictures: HashMap<i32, Drawn>,
}

impl Menu {
    fn new(key: String, lines: Option<Vec<Entry>>, ui: Ui) -> Self {
        fn learn(lines: &[Entry], ui: Ui, out: &mut HashMap<i32, Drawn>) {
            for line in lines {
                if let Some(icon) = &line.icon {
                    out.insert(line.id, Drawn::new(icon, ui));
                }
                learn(&line.children, ui, out);
            }
        }
        let mut pictures = HashMap::new();
        learn(lines.as_deref().unwrap_or_default(), ui, &mut pictures);
        Self {
            key,
            lines,
            pictures,
        }
    }

    pub fn picture(&self, id: i32) -> Option<&Drawn> {
        self.pictures.get(&id)
    }
}

#[derive(Default)]
pub struct Tray {
    items: Vec<Item>,
    pictures: HashMap<String, Drawn>,
    host: Option<Host>,
    /// (output, key); no key for the arrow.
    hover: Option<(String, Option<String>)>,
    pressed: Option<String>,
    dragged: bool,
    /// Whose menu was asked for, on which output and where.
    wanted: Option<(String, String, f32)>,
    /// The wheel's steps not yet passed on.
    wheel: f32,
    pub menu: Option<Menu>,
}

fn choice(settings: &Settings) -> Choice {
    let t = &settings.tray;
    Choice {
        order: t.order.clone(),
        hidden: t.hidden.clone(),
        pinned: t.pinned.clone(),
    }
}

fn keep(settings: &Settings, choice: Choice) -> Settings {
    let mut new = settings.clone();
    new.tray.order = choice.order;
    new.tray.hidden = choice.hidden;
    new.tray.pinned = choice.pinned;
    new
}

impl Tray {
    /// Begin to listen, unless the person wants no tray.
    pub fn start(&mut self, settings: &Settings) {
        if settings.tray.show && self.host.is_none() {
            self.host = Some(Host::start(|event| ext::send(Ext::Tray(event))));
        }
    }

    pub fn send(&self, command: Command) {
        if let Some(host) = &self.host {
            host.send(command);
        }
    }

    pub fn item(&self, key: &str) -> Option<&Item> {
        self.items.iter().find(|i| i.key == key)
    }

    pub fn picture(&self, key: &str) -> Option<&Drawn> {
        self.pictures.get(key)
    }

    /// The items now. Returns settings to keep when a program is new.
    fn set(&mut self, items: Vec<Item>, ui: Ui, settings: &Settings) -> Option<Settings> {
        for item in &items {
            let same = self
                .item(&item.key)
                .is_some_and(|old| old.icon == item.icon);
            if !same || !self.pictures.contains_key(&item.key) {
                match &item.icon {
                    Some(icon) => {
                        self.pictures.insert(item.key.clone(), Drawn::new(icon, ui));
                    }
                    None => {
                        self.pictures.remove(&item.key);
                    }
                }
            }
        }
        self.pictures
            .retain(|key, _| items.iter().any(|i| i.key == *key));
        self.items = items;
        let mut new = settings.clone();
        for item in &self.items {
            let known = &mut new.tray.order;
            if !known.contains(&item.program) && known.len() < KNOWN {
                known.push(item.program.clone());
            }
        }
        (new != *settings).then_some(new)
    }

    /// The colours have changed.
    pub fn repaint(&mut self, ui: Ui) {
        self.pictures = self
            .items
            .iter()
            .filter_map(|i| Some((i.key.clone(), Drawn::new(i.icon.as_ref()?, ui))))
            .collect();
    }

    /// The items on the bar, and those behind the arrow.
    pub fn parts(&self, settings: &Settings) -> (Vec<&Item>, Vec<&Item>) {
        if !settings.tray.show {
            return (Vec::new(), Vec::new());
        }
        let programs: Vec<&str> = self.items.iter().map(|i| i.program.as_str()).collect();
        let (bar, rest) = order::arrange(&programs, &choice(settings));
        let pick = |at: Vec<usize>| at.into_iter().map(|i| &self.items[i]).collect();
        (pick(bar), pick(rest))
    }

    /// Places for the keyboard: the icons, and the arrow.
    pub fn stops(&self, settings: &Settings) -> usize {
        let (bar, rest) = self.parts(settings);
        bar.len() + usize::from(!rest.is_empty())
    }

    /// The room it takes, without a name.
    pub fn width(&self, settings: &Settings) -> f32 {
        self.stops(settings) as f32 * ROOM
    }

    fn shown(&self, settings: &Settings) -> Vec<String> {
        let (bar, rest) = self.parts(settings);
        bar.iter().chain(&rest).map(|i| i.program.clone()).collect()
    }

    /// Put `key` where `target` is; on the bar or behind the arrow.
    pub fn moved(
        &self,
        settings: &Settings,
        key: &str,
        target: Option<&str>,
        on_bar: bool,
    ) -> Option<Settings> {
        let program = &self.item(key)?.program;
        let shown = self.shown(settings);
        let shown: Vec<&str> = shown.iter().map(String::as_str).collect();
        let mut choice = choice(settings);
        match target.and_then(|t| self.item(t)) {
            Some(target) if on_bar => {
                order::swap(&mut choice, &shown, program, &target.program);
            }
            _ => order::place(&mut choice, &shown, program, None, on_bar),
        }
        Some(keep(settings, choice))
    }

    /// Ask for the menu of `key`, to open at `x` once it is there.
    pub fn ask_menu(&mut self, key: &str, output: String, x: f32) {
        let Some(item) = self.item(key) else { return };
        if item.has_menu {
            self.wanted = Some((key.to_owned(), output, x));
            self.send(Command::OpenMenu(key.to_owned()));
        } else {
            self.send(Command::ContextMenu(key.to_owned(), x as i32, BELOW));
        }
    }

    pub fn activate(&mut self, key: &str, output: String, x: f32) {
        let Some(item) = self.item(key) else { return };
        if item.menu_only {
            return self.ask_menu(key, output, x);
        }
        // Should the program want its menu shown instead.
        self.wanted = Some((key.to_owned(), output, x));
        let pass = crate::link::pass();
        self.send(Command::Activate(key.to_owned(), x as i32, BELOW, pass));
    }

    pub fn close_menu(&mut self) {
        if let Some(menu) = self.menu.take() {
            self.send(Command::CloseMenu(menu.key));
        }
    }

    /// A button was let go somewhere else.
    pub fn released(&mut self) {
        if self.hover.is_none() {
            self.pressed = None;
            self.dragged = false;
        }
    }

    pub fn act(&mut self, act: Act, settings: &Settings, output: String, x: f32) -> Then {
        match act {
            Act::Open(key) => self.activate(&key, output, x),
            Act::Menu(key) => self.ask_menu(&key, output, x),
            Act::Click(key, id) => {
                let pass = crate::link::pass();
                self.send(Command::Click(key, id, pass));
            }
            Act::Sub(key, id) => self.send(Command::OpenSub(key, id)),
            Act::Show(key) => return Then::keep(self.moved(settings, &key, None, true)),
        }
        Then::Nothing
    }

    pub fn message(&mut self, message: Msg, settings: &Settings, x: f32) -> Then {
        match message {
            Msg::Enter(output, key) => {
                if let Some(pressed) = self.pressed.clone()
                    && key.as_ref() != Some(&pressed)
                {
                    self.dragged = true;
                    let to_bar = key.is_some();
                    return Then::keep(self.moved(settings, &pressed, key.as_deref(), to_bar));
                }
                self.hover = Some((output, key));
            }
            Msg::Leave => self.hover = None,
            Msg::Press(key) => {
                self.pressed = Some(key);
                self.dragged = false;
            }
            Msg::Release(output, key) => {
                let click = self.pressed.take().as_deref() == Some(&key) && !self.dragged;
                self.dragged = false;
                if click {
                    self.activate(&key, output, x);
                    return Then::Close;
                }
            }
            Msg::Menu(output, key) => {
                // Its own menu is open: only close it.
                let open = self.menu.as_ref().is_some_and(|m| m.key == key);
                if !open {
                    self.ask_menu(&key, output, x);
                }
                return Then::Close;
            }
            Msg::Middle(key) => {
                let pass = crate::link::pass();
                self.send(Command::Secondary(key, x as i32, BELOW, pass));
            }
            Msg::Scroll(key, delta) => {
                let (dx, dy) = match delta {
                    ScrollDelta::Lines { x, y } => (x, y),
                    ScrollDelta::Pixels { x, y } => (x / 40.0, y / 40.0),
                };
                let sideways = dx.abs() > dy.abs();
                self.wheel += if sideways { dx } else { dy };
                let steps = self.wheel.trunc();
                if steps != 0.0 {
                    self.wheel -= steps;
                    // As a wheel counts: 120 for one notch.
                    let by = (steps.clamp(-10.0, 10.0) * 120.0) as i32;
                    self.send(Command::Scroll(key, by, sideways));
                }
            }
            Msg::More(output) => return Then::Open(output, Kind::Tray),
        }
        Then::Nothing
    }

    pub fn event(&mut self, event: Event, ui: Ui, settings: &Settings) -> Then {
        match event {
            Event::Items(items) => {
                let new = self.set(items, ui, settings);
                let gone = self
                    .menu
                    .as_ref()
                    .is_some_and(|m| self.item(&m.key).is_none());
                match new {
                    Some(new) => Then::Keep(Box::new(new)),
                    None if gone => Then::Close,
                    None => Then::Refresh,
                }
            }
            Event::Menu(key, lines) => {
                if self.menu.as_ref().is_some_and(|m| m.key == key) {
                    self.menu = Some(Menu::new(key, lines, ui));
                    return Then::Refresh;
                }
                if self.wanted.as_ref().is_some_and(|w| w.0 == key)
                    && let Some((_, output, x)) = self.wanted.take()
                {
                    return Then::Menu(output, x, Box::new(Menu::new(key, lines, ui)));
                }
                self.send(Command::CloseMenu(key));
                Then::Nothing
            }
            Event::ShowMenu(key) => {
                if let Some((wanted, output, x)) = self.wanted.clone()
                    && wanted == key
                {
                    self.ask_menu(&key, output, x);
                }
                Then::Nothing
            }
        }
    }

    pub fn view<'a>(
        &'a self,
        data: &'a Data,
        output: &'a str,
        focus: Option<usize>,
        names: bool,
    ) -> Element<'a, Message> {
        let ui = data.ui;
        let (bar, rest) = self.parts(&data.settings);
        if bar.is_empty() && rest.is_empty() {
            return Space::new().into();
        }
        let hover = self.hover.as_ref().filter(|h| h.0 == output);
        let mut line = row![].align_y(Alignment::Center);
        // The bar is too low for a bubble, so the name goes beside the icons.
        let named = hover
            .map(|h| h.1.as_deref())
            .or_else(|| focus.map(|at| bar.get(at).map(|i| i.key.as_str())))
            .map(|key| {
                key.and_then(|k| self.item(k))
                    .map_or("More apps", |i| i.name.as_str())
            });
        if let Some(name) = named.filter(|_| names) {
            line = line.push(
                container(
                    text(name)
                        .size(13)
                        .color(ui.rail_ink().scale_alpha(0.8))
                        .wrapping(text::Wrapping::None),
                )
                .max_width(220)
                .clip(true)
                .padding(Padding {
                    right: 8.0,
                    ..Padding::ZERO
                }),
            );
        }
        for (i, item) in bar.iter().enumerate() {
            let over = hover.is_some_and(|h| h.1.as_deref() == Some(item.key.as_str()));
            let place = |m: Msg| Message::Tray(m);
            let (o, k) = (output.to_owned(), item.key.clone());
            let key = item.key.clone();
            line = line.push(
                mouse_area(cell(
                    ui,
                    face(self, item, ICON, ui.rail_ink(), true, ui),
                    over,
                    focus == Some(i),
                ))
                .on_enter(place(Msg::Enter(o.clone(), Some(k.clone()))))
                .on_exit(place(Msg::Leave))
                .on_press(place(Msg::Press(k.clone())))
                .on_release(place(Msg::Release(o.clone(), k.clone())))
                .on_right_release(place(Msg::Menu(o, k.clone())))
                .on_middle_release(place(Msg::Middle(k)))
                .on_scroll(move |d| Message::Tray(Msg::Scroll(key.clone(), d))),
            );
        }
        // While one is dragged there is always a place to put it away.
        if !rest.is_empty() || (self.pressed.is_some() && self.dragged) {
            let over = hover.is_some_and(|h| h.1.is_none());
            let dot = rest.iter().any(|i| i.dot);
            let arrow = glyph::line(glyph::CHEVRON_DOWN, 16.0, ui.rail_ink()).into();
            line = line.push(
                mouse_area(cell(
                    ui,
                    dotted(arrow, dot, 16.0, ui),
                    over,
                    focus == Some(bar.len()),
                ))
                .on_enter(Message::Tray(Msg::Enter(output.to_owned(), None)))
                .on_exit(Message::Tray(Msg::Leave))
                .on_release(Message::Tray(Msg::More(output.to_owned()))),
            );
        }
        line.into()
    }
}

/// What the shell does after a message.
pub enum Then {
    Nothing,
    Refresh,
    Close,
    Open(String, Kind),
    Menu(String, f32, Box<Menu>),
    Keep(Box<Settings>),
}

impl Then {
    fn keep(settings: Option<Settings>) -> Self {
        settings.map_or(Self::Nothing, |s| Self::Keep(Box::new(s)))
    }
}

fn cell<'a>(
    ui: Ui,
    content: Element<'a, Message>,
    over: bool,
    focus: bool,
) -> Element<'a, Message> {
    let veil = ui.rail_ink().scale_alpha(if over { 0.16 } else { 0.0 });
    let ring = if focus {
        ui.accent()
    } else {
        Color::TRANSPARENT
    };
    container(content)
        .center_x(ROOM)
        .center_y(30)
        .style(move |_| container::Style {
            background: Some(veil.into()),
            border: iced::border::rounded(8).width(2).color(ring),
            ..container::Style::default()
        })
        .into()
}

fn dotted<'a>(picture: Element<'a, Message>, dot: bool, size: f32, ui: Ui) -> Element<'a, Message> {
    if !dot {
        return picture;
    }
    let accent = ui.accent();
    let dot = container(Space::new().width(7).height(7)).style(move |_| container::Style {
        background: Some(accent.into()),
        border: iced::border::rounded(4),
        ..container::Style::default()
    });
    stack![
        picture,
        container(dot)
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(Alignment::End)
            .align_y(Alignment::Start)
    ]
    .width(size)
    .height(size)
    .into()
}

/// An item's picture, its first letter when it has none.
pub fn face<'a>(
    tray: &Tray,
    item: &Item,
    size: f32,
    ink: Color,
    on_bar: bool,
    ui: Ui,
) -> Element<'a, Message> {
    let picture = match tray.picture(&item.key) {
        Some(drawn) => drawn.view(size, ink, on_bar),
        None => {
            let first = item.name.chars().next().unwrap_or('?').to_uppercase();
            container(
                text(first.to_string())
                    .size(12)
                    .font(nexus_ui::bold())
                    .color(ink),
            )
            .center_x(size)
            .center_y(size)
            .style(move |_| container::Style {
                background: Some(ink.scale_alpha(0.18).into()),
                border: iced::border::rounded(5),
                ..container::Style::default()
            })
            .into()
        }
    };
    dotted(picture, item.dot, size, ui)
}

pub fn effect(act: Act) -> Effect {
    Effect::Tray(act)
}

#[cfg(test)]
mod tests {
    use super::*;
    use nexus_tray::Status;

    fn item(key: &str) -> Item {
        Item {
            key: key.into(),
            program: format!("p-{key}"),
            name: key.into(),
            status: Status::Active,
            icon: None,
            dot: false,
            menu_only: false,
            has_menu: true,
        }
    }

    fn keys(items: &[&Item]) -> Vec<String> {
        items.iter().map(|i| i.key.clone()).collect()
    }

    #[test]
    fn new_programs_are_remembered_and_can_be_put_away_and_back() {
        let ui = Ui::new(&nexus_config::Appearance::default());
        let mut tray = Tray::default();
        let mut settings = Settings::default();
        let items: Vec<Item> = ["a", "b", "c"].map(item).into();
        settings = tray.set(items.clone(), ui, &settings).unwrap();
        assert_eq!(settings.tray.order, ["p-a", "p-b", "p-c"]);
        assert!(tray.set(items, ui, &settings).is_none(), "told only once");
        settings = tray.moved(&settings, "a", None, false).unwrap();
        let (bar, rest) = tray.parts(&settings);
        assert_eq!(
            (keys(&bar), keys(&rest)),
            (vec!["b".into(), "c".into()], vec!["a".to_owned()])
        );
        assert_eq!(tray.stops(&settings), 3);
        settings = tray.moved(&settings, "a", None, true).unwrap();
        assert!(tray.parts(&settings).1.is_empty());
        settings.tray.show = false;
        assert_eq!(tray.stops(&settings), 0);
    }

    #[test]
    fn a_menu_opens_only_when_it_was_asked_for() {
        let ui = Ui::new(&nexus_config::Appearance::default());
        let settings = Settings::default();
        let mut tray = Tray::default();
        tray.set(vec![item("a"), item("b")], ui, &settings);
        let menu = |key: &str| Event::Menu(key.into(), Some(Vec::new()));
        assert!(matches!(
            tray.event(menu("a"), ui, &settings),
            Then::Nothing
        ));
        tray.ask_menu("a", "out".into(), 5.0);
        tray.ask_menu("b", "out".into(), 9.0);
        // The first one answers too late.
        assert!(matches!(
            tray.event(menu("a"), ui, &settings),
            Then::Nothing
        ));
        let Then::Menu(_, x, open) = tray.event(menu("b"), ui, &settings) else {
            panic!()
        };
        assert_eq!((x, open.key.as_str()), (9.0, "b"));
        tray.menu = Some(*open);
        // Its program goes: so does the menu.
        let left = Event::Items(vec![item("a")]);
        let mut known = settings.clone();
        known.tray.order = vec!["p-a".into(), "p-b".into()];
        assert!(matches!(tray.event(left, ui, &known), Then::Close));
    }
}
