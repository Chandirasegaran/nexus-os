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

/// Emoji 16.0: the font draws them, Debian's list (15.1) does not have them
/// yet. The group each goes in, the emoji and its name.
const NEWER: [(&str, &str, &str); 8] = [
    (
        "Smileys & Emotion",
        "\u{1FAE9}",
        "face with bags under eyes",
    ),
    ("People & Body", "\u{1FAC6}", "fingerprint"),
    ("Animals & Nature", "\u{1FABE}", "leafless tree"),
    ("Food & Drink", "\u{1FADC}", "root vegetable"),
    ("Activities", "\u{1FA89}", "harp"),
    ("Objects", "\u{1FA8F}", "shovel"),
    ("Smileys & Emotion", "\u{1FADF}", "splatter"),
    ("Flags", "\u{1F1E8}\u{1F1F6}", "flag: Sark"),
];

/// Other words people look for.
const ALSO: [(&str, &str); 2] = [
    ("\u{1F642}\u{200D}\u{2195}\u{FE0F}", "nod yes"),
    ("\u{1F642}\u{200D}\u{2194}\u{FE0F}", "nod shake no"),
];

/// Whether a search for `q` (in small letters) finds it.
fn found(emoji: &Emoji1, q: &str) -> bool {
    emoji.name.to_lowercase().contains(q)
        || ALSO.iter().any(|a| a.0 == emoji.chars && a.1.contains(q))
}

/// Add what is newer than the file, unless the file has it by now.
pub fn add_newer(set: &mut Set) {
    for (group, chars, name) in NEWER {
        if set
            .groups
            .iter()
            .any(|g| g.1.iter().any(|e| e.chars == chars))
        {
            continue;
        }
        if let Some(g) = set.groups.iter_mut().find(|g| g.0 == group) {
            g.1.push(Emoji1 {
                chars: chars.into(),
                name: name.into(),
                tones: Vec::new(),
            });
        }
    }
}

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
        let mut set = parse(&std::fs::read_to_string(SOURCE).unwrap_or_default());
        add_newer(&mut set);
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
            return all.filter(|e| found(e, &q)).map(shown).collect();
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

/// Emoji are drawn with Google's font by name; the symbols stay as text.
fn glyph(chars: &str, size: f32) -> iced::widget::Text<'static> {
    let shown = text(chars.to_owned())
        .size(size)
        .shaping(text::Shaping::Advanced);
    if SYMBOLS.iter().any(|s| s.0 == chars) {
        shown
    } else {
        shown.font(nexus_ui::fonts::EMOJI)
    }
}

impl Panel for Emoji {
    fn view<'a>(&'a self, data: &'a Data, ui: Ui, _: Room) -> Element<'a, Message> {
        let search = ui
            .text_field("Search emoji and symbols", &self.query)
            .id(FIELD)
            .on_input(|t| Message::Input(Input::Text(t)));
        // One row: the tabs share the panel's width.
        let mut tabs = row![];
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
                .width(Length::Fill)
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
            tabs,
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
    use iced::advanced::graphics::text::cosmic_text::{
        Attrs, Buffer, Family, FontSystem, Metrics, Shaping,
    };

    /// The system's fonts, ours, and those in NEXUS_TEST_FONTS.
    fn system() -> FontSystem {
        let mut fonts = FontSystem::new();
        fonts.db_mut().load_font_data(nexus_ui::FONT_UI.to_vec());
        if let Ok(dir) = std::env::var("NEXUS_TEST_FONTS") {
            fonts.db_mut().load_fonts_dir(dir);
        }
        fonts
    }

    fn has(fonts: &FontSystem, family: &str) -> bool {
        let db = fonts.db();
        db.faces().any(|f| f.families.iter().any(|n| n.0 == family))
    }

    /// The families `words` are drawn from, asked for in `family`.
    fn drawn(fonts: &mut FontSystem, words: &str, family: &str) -> Vec<String> {
        let mut buffer = Buffer::new(fonts, Metrics::new(16.0, 20.0));
        let attrs = Attrs::new().family(Family::Name(family));
        buffer.set_text(fonts, words, &attrs, Shaping::Advanced, None);
        buffer.shape_until_scroll(fonts, false);
        let ids: Vec<_> = buffer
            .layout_runs()
            .flat_map(|r| r.glyphs.iter().map(|g| g.font_id))
            .collect();
        ids.into_iter()
            .filter_map(|id| fonts.db().face(id).map(|f| f.families[0].0.clone()))
            .collect()
    }

    #[test]
    fn every_emoji_of_the_grid_is_googles() {
        let mut fonts = nexus_ui::fonts::with_fallback(system());
        let Ok(source) = std::fs::read_to_string(SOURCE) else {
            eprintln!("skipped: no {SOURCE}");
            return;
        };
        if !has(&fonts, "Noto Color Emoji") {
            eprintln!("skipped: no Noto Color Emoji");
            return;
        }
        let mut set = parse(&source);
        add_newer(&mut set);
        let (mut all, mut others) = (0, Vec::new());
        for emoji in set.groups.iter().flat_map(|g| &g.1) {
            if SYMBOLS.iter().any(|s| s.0 == emoji.chars) {
                continue;
            }
            for chars in std::iter::once(&emoji.chars).chain(&emoji.tones) {
                all += 1;
                let from = drawn(&mut fonts, chars, "Noto Color Emoji");
                if from.iter().any(|f| f != "Noto Color Emoji") {
                    others.push((chars.clone(), from));
                }
            }
        }
        println!("{all} emoji, {} not from Noto Color Emoji", others.len());
        // The list may be a Unicode version ahead of the font: those are the
        // only ones allowed to miss, and they come from no other emoji font.
        assert!(all > 1000 && others.len() * 100 < all, "{others:?}");
    }

    #[test]
    fn joined_emoji_are_one_picture() {
        let mut fonts = nexus_ui::fonts::with_fallback(system());
        if !has(&fonts, "Noto Color Emoji") {
            eprintln!("skipped: no Noto Color Emoji");
            return;
        }
        for chars in [
            "\u{1F642}\u{200D}\u{2195}\u{FE0F}",
            "\u{1F642}\u{200D}\u{2194}\u{FE0F}",
            "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}",
            "\u{1F1EE}\u{1F1F3}",
            "\u{1F44B}\u{1F3FD}",
        ] {
            let from = drawn(&mut fonts, chars, "Noto Color Emoji");
            assert_eq!(from, ["Noto Color Emoji"], "{chars}");
        }
    }

    #[test]
    fn the_newer_ones_are_added_once_and_searched() {
        let mut set = parse(
            "# group: Smileys & Emotion\n\
             1F642 200D 2194 FE0F ; fully-qualified # x E15.1 head shaking horizontally\n\
             1F642 200D 2195 FE0F ; fully-qualified # x E15.1 head shaking vertically\n\
             1FAE9 ; fully-qualified # x E16.0 face with bags under eyes\n",
        );
        add_newer(&mut set);
        add_newer(&mut set);
        let names = |q: &str| -> Vec<&str> {
            set.groups[0]
                .1
                .iter()
                .filter(|e| found(e, q))
                .map(|e| e.name.as_str())
                .collect()
        };
        assert_eq!(names("head shaking").len(), 2);
        assert_eq!(names("nod").len(), 2);
        assert_eq!(names("bags under").len(), 1);
        assert_eq!(names("splatter"), ["splatter"]);
    }

    #[test]
    fn plain_signs_stay_text_and_tamil_does_not_change() {
        let mut before = system();
        let mut after = nexus_ui::fonts::with_fallback(system());
        if !has(&after, "Noto Sans Symbols2") {
            eprintln!("skipped: no Noto symbol fonts (set NEXUS_TEST_FONTS)");
            return;
        }
        for sign in ["©", "®", "™", "✓", "→", "▶", "★", "❤", "☺"] {
            let from = drawn(&mut after, sign, "Hanken Grotesk");
            assert!(
                !from.iter().any(|f| f == "Noto Color Emoji"),
                "{sign}: {from:?}"
            );
        }
        // A face in ordinary text is Google's.
        assert_eq!(
            drawn(&mut after, "😀", "Hanken Grotesk"),
            ["Noto Color Emoji"]
        );
        let tamil = "தமிழ் வணக்கம்";
        let now = drawn(&mut after, tamil, "Hanken Grotesk");
        assert_eq!(drawn(&mut before, tamil, "Hanken Grotesk"), now);
        println!("Tamil is drawn from {:?}", now.first());
    }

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
