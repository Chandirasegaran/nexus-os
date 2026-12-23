//! Emoji and symbols (Win+.), from Unicode's `emoji-test.txt` as Debian's
//! `unicode-data` installs it (Unicode License v3). Names are CLDR's.

use super::{Input, Panel, Place, Press, Room};
use crate::{
    app::{Data, Message},
    effect::Effect,
};
use iced::{
    Alignment, Element, Length,
    keyboard::key::Named,
    widget::{Space, column, container, row, text},
};
use nexus_ui::{Kind, Ui, nav::Ring};
use std::collections::HashMap;

pub const FIELD: &str = "emoji-search";
const COLUMNS: usize = 8;
const PAGE: usize = COLUMNS * 6;
const SOURCE: &str = "/usr/share/unicode/emoji/emoji-test.txt";
const TONES: [&str; 5] = [
    "light skin tone",
    "medium-light skin tone",
    "medium skin tone",
    "medium-dark skin tone",
    "dark skin tone",
];
/// Symbols people look for that are not emoji.
const SYMBOLS: &[(&str, &str)] = &[
    ("©", "copyright"),
    ("®", "registered"),
    ("™", "trade mark"),
    ("°", "degree"),
    ("±", "plus minus"),
    ("×", "multiply times"),
    ("÷", "divide"),
    ("≠", "not equal"),
    ("≈", "almost equal"),
    ("≤", "less than or equal"),
    ("≥", "greater than or equal"),
    ("∞", "infinity"),
    ("√", "square root"),
    ("∑", "sum"),
    ("π", "pi"),
    ("µ", "micro"),
    ("€", "euro"),
    ("£", "pound"),
    ("¥", "yen"),
    ("₹", "rupee"),
    ("¢", "cent"),
    ("§", "section"),
    ("¶", "paragraph"),
    ("†", "dagger"),
    ("•", "bullet"),
    ("…", "ellipsis"),
    ("–", "en dash"),
    ("—", "em dash"),
    ("“", "left double quote"),
    ("”", "right double quote"),
    ("‘", "left single quote"),
    ("’", "right single quote"),
    ("«", "left guillemet"),
    ("»", "right guillemet"),
    ("←", "arrow left"),
    ("→", "arrow right"),
    ("↑", "arrow up"),
    ("↓", "arrow down"),
    ("↔", "arrow left right"),
    ("⇒", "implies"),
    ("✓", "check"),
    ("✗", "cross"),
    ("★", "star"),
    ("½", "one half"),
    ("¼", "one quarter"),
    ("¾", "three quarters"),
    ("²", "squared"),
    ("³", "cubed"),
];

#[derive(Debug, Clone)]
pub struct Emoji1 {
    pub chars: String,
    pub name: String,
    /// The five skin tones, when it has them.
    pub tones: Vec<String>,
}

#[derive(Debug, Default)]
pub struct Set {
    pub groups: Vec<(String, Vec<Emoji1>)>,
}

pub fn parse(source: &str) -> Set {
    let mut set = Set::default();
    let mut at: HashMap<String, (usize, usize)> = HashMap::new();
    for line in source.lines() {
        if let Some(group) = line.strip_prefix("# group: ") {
            if group != "Component" {
                set.groups.push((group.to_owned(), Vec::new()));
            }
            continue;
        }
        let Some((codes, rest)) = line.split_once(';') else {
            continue;
        };
        let Some((status, comment)) = rest.split_once('#') else {
            continue;
        };
        if codes.starts_with('#') || status.trim() != "fully-qualified" {
            continue;
        }
        let Some(chars) = codes
            .split_whitespace()
            .map(|h| u32::from_str_radix(h, 16).ok().and_then(char::from_u32))
            .collect::<Option<String>>()
        else {
            continue;
        };
        // `😀 E1.0 grinning face`
        let mut words = comment.trim().splitn(3, ' ');
        let (Some(_), Some(_), Some(name)) = (words.next(), words.next(), words.next()) else {
            continue;
        };
        if let Some((base, tone)) = name.split_once(": ")
            && let Some(tone) = TONES.iter().position(|t| *t == tone)
        {
            if let Some(&(g, i)) = at.get(base) {
                let tones = &mut set.groups[g].1[i].tones;
                if tones.len() == tone {
                    tones.push(chars);
                }
            }
            continue;
        }
        if name.contains("skin tone") {
            continue;
        }
        if let Some(g) = set.groups.len().checked_sub(1) {
            at.insert(name.to_owned(), (g, set.groups[g].1.len()));
            set.groups[g].1.push(Emoji1 {
                chars,
                name: name.to_owned(),
                tones: Vec::new(),
            });
        }
    }
    set.groups.retain(|g| !g.1.is_empty());
    set.groups.push((
        "Symbols and punctuation".into(),
        SYMBOLS
            .iter()
            .map(|(c, n)| Emoji1 {
                chars: (*c).into(),
                name: (*n).into(),
                tones: Vec::new(),
            })
            .collect(),
    ));
    set
}

impl Emoji1 {
    pub fn with_tone(&self, tone: u8) -> &str {
        match (tone as usize).checked_sub(1) {
            Some(i) => self.tones.get(i).unwrap_or(&self.chars),
            None => &self.chars,
        }
    }
}

pub struct Emoji {
    set: Set,
    /// 0 is recent, then the groups.
    tab: usize,
    query: String,
    page: usize,
    ring: Ring,
}

impl Emoji {
    pub fn new(data: &Data) -> Self {
        let set = parse(&std::fs::read_to_string(SOURCE).unwrap_or_default());
        Self {
            set,
            tab: usize::from(data.settings.emoji.recent.is_empty()),
            query: String::new(),
            page: 0,
            ring: Ring::default(),
        }
    }

    /// What the grid holds: search results, or the tab's.
    fn list(&self, data: &Data) -> Vec<(String, String)> {
        let tone = data.settings.emoji.skin_tone;
        let all = self.set.groups.iter().flat_map(|g| &g.1);
        let shown = |e: &Emoji1| (e.with_tone(tone).to_owned(), e.name.clone());
        let q = self.query.trim().to_lowercase();
        if !q.is_empty() {
            return all
                .filter(|e| e.name.to_lowercase().contains(&q))
                .map(shown)
                .collect();
        }
        match self.tab.checked_sub(1) {
            Some(g) => self
                .set
                .groups
                .get(g)
                .map(|g| g.1.iter().map(shown).collect())
                .unwrap_or_default(),
            None => data
                .settings
                .emoji
                .recent
                .iter()
                .map(|c| (c.clone(), String::new()))
                .collect(),
        }
    }
}

fn glyph(chars: &str, size: f32) -> iced::widget::Text<'static> {
    text(chars.to_owned())
        .size(size)
        .shaping(text::Shaping::Advanced)
}

impl Panel for Emoji {
    fn view<'a>(&'a self, data: &'a Data, ui: Ui, _: Room) -> Element<'a, Message> {
        let search = ui
            .text_field("Search emoji and symbols", &self.query)
            .id(FIELD)
            .on_input(|t| Message::Input(Input::Text(t)));
        let mut tabs = row![].spacing(2);
        let marks = std::iter::once("\u{1F558}".to_owned()).chain(
            self.set
                .groups
                .iter()
                .map(|g| g.1.first().map(|e| e.chars.clone()).unwrap_or_default()),
        );
        for (i, mark) in marks.enumerate() {
            tabs = tabs.push(
                ui.icon_button(
                    glyph(&mark, 15.0).color(ui.ink()),
                    Some(Message::Input(Input::Tab(i as i32))),
                    self.tab == i && self.query.is_empty(),
                    false,
                )
                .width(32)
                .height(32),
            );
        }
        let list = self.list(data);
        let pages = list.len().div_ceil(PAGE).max(1);
        let page = self.page.min(pages - 1);
        let mut grid = column![].spacing(2);
        for (r, chunk) in list
            .iter()
            .skip(page * PAGE)
            .take(PAGE)
            .collect::<Vec<_>>()
            .chunks(COLUMNS)
            .enumerate()
        {
            let mut line = row![].spacing(2);
            for (c, (chars, _)) in chunk.iter().enumerate() {
                let i = page * PAGE + r * COLUMNS + c;
                line = line.push(
                    ui.icon_button(
                        glyph(chars, 22.0).color(ui.ink()),
                        Some(Message::Input(Input::Activate(i))),
                        false,
                        self.ring.is(i),
                    )
                    .width(40)
                    .height(40),
                );
            }
            grid = grid.push(line);
        }
        if self.set.groups.len() < 2 {
            grid = grid.push(ui.muted("Emoji data (unicode-data) is not installed."));
        } else if list.is_empty() {
            grid = grid.push(ui.muted("Nothing here yet."));
        }
        let name = self
            .ring
            .at
            .and_then(|i| list.get(i))
            .map(|e| e.1.clone())
            .unwrap_or_default();

        let tone = data.settings.emoji.skin_tone;
        let mut tones = row![].spacing(2).align_y(Alignment::Center);
        for (i, sample) in ["✋", "✋🏻", "✋🏼", "✋🏽", "✋🏾", "✋🏿"].iter().enumerate()
        {
            tones = tones.push(
                ui.icon_button(
                    glyph(sample, 14.0).color(ui.ink()),
                    Some(Message::Do(Effect::SkinTone(i as u8))),
                    tone == i as u8,
                    false,
                )
                .width(28)
                .height(28),
            );
        }
        let pager = row![
            ui.button(
                "‹",
                Kind::Plain,
                (page > 0).then_some(Message::Input(Input::Tab(-1))),
                false
            )
            .height(28),
            ui.muted(format!("{} of {pages}", page + 1)).size(13),
            ui.button(
                "›",
                Kind::Plain,
                (page + 1 < pages).then_some(Message::Input(Input::Tab(-2))),
                false
            )
            .height(28),
        ]
        .spacing(8)
        .align_y(Alignment::Center);
        let content = column![
            search,
            tabs.wrap(),
            container(grid).height(250),
            container(ui.muted(name).size(13)).height(18).clip(true),
            row![tones, Space::new().width(Length::Fill), pager].align_y(Alignment::Center),
        ]
        .spacing(8)
        .padding(14);
        ui.panel(content, 16.0).width(362).into()
    }

    fn place(&self, _: &Data, _: Room) -> Place {
        Place::bottom(Alignment::End, 8.0)
    }

    fn key(&mut self, press: &Press, data: &Data) -> Vec<Effect> {
        let len = self.list(data).len();
        if press.is(Named::Enter) {
            let at = self.ring.at.unwrap_or(0);
            return self.input(Input::Activate(at), data);
        }
        let step = if press.is(Named::ArrowDown) {
            COLUMNS as isize
        } else if press.is(Named::ArrowUp) {
            -(COLUMNS as isize)
        } else if press.is(Named::ArrowRight) {
            1
        } else if press.is(Named::ArrowLeft) {
            -1
        } else if press.is(Named::PageDown) {
            PAGE as isize
        } else if press.is(Named::PageUp) {
            -(PAGE as isize)
        } else if press.is(Named::Tab) {
            let tabs = self.set.groups.len() + 1;
            let by = if press.modifiers.shift() { tabs - 1 } else { 1 };
            self.tab = (self.tab + by) % tabs;
            self.page = 0;
            self.ring = Ring::default();
            return Vec::new();
        } else {
            return Vec::new();
        };
        if len > 0 {
            let at = match self.ring.at {
                Some(i) => (i as isize + step).clamp(0, len as isize - 1),
                None => 0,
            } as usize;
            self.ring.at = Some(at);
            self.page = at / PAGE;
        }
        Vec::new()
    }

    fn input(&mut self, input: Input, data: &Data) -> Vec<Effect> {
        match input {
            Input::Text(t) => {
                self.query = t;
                self.page = 0;
                self.ring = Ring::first();
            }
            Input::Tab(-1) => self.page = self.page.saturating_sub(1),
            Input::Tab(-2) => self.page += 1,
            Input::Tab(i) => {
                self.tab = i.max(0) as usize;
                self.query.clear();
                self.page = 0;
                self.ring = Ring::default();
            }
            Input::Activate(i) => {
                if let Some((chars, _)) = self.list(data).get(i) {
                    return vec![Effect::Close, Effect::Type(chars.clone())];
                }
            }
            _ => {}
        }
        Vec::new()
    }

    fn field(&self) -> Option<&'static str> {
        Some(FIELD)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_names_and_tones() {
        let set = parse(
            "# group: People & Body\n\
             1F44B ; fully-qualified # 👋 E0.6 waving hand\n\
             1F44B 1F3FB ; fully-qualified # 👋🏻 E1.0 waving hand: light skin tone\n\
             1F44B 1F3FC ; fully-qualified # 👋🏼 E1.0 waving hand: medium-light skin tone\n\
             263A ; unqualified # ☺ E0.6 smiling face\n\
             # group: Component\n",
        );
        assert_eq!(set.groups.len(), 2);
        let hand = &set.groups[0].1[0];
        assert_eq!(
            (hand.chars.as_str(), hand.name.as_str()),
            ("👋", "waving hand")
        );
        assert_eq!(hand.with_tone(1), "👋🏻");
        assert_eq!(hand.with_tone(5), "👋", "missing tones keep the plain one");
    }
}
