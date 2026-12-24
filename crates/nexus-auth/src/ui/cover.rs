//! The cover: what the lock screen shows before anyone asks to sign in.

use super::{Colours, Control, Message, Screen};
use iced::{
    Alignment, Background, Border, Color, Element, Length,
    widget::{button, column, container, image, row, space, text},
};
use iced::advanced::{
    graphics::text::Paragraph,
    text::{Paragraph as _, Text},
};
use nexus_ui::{glyph, icons::Picture, weight};

/// Longest title, artist or notice shown.
const CUT: usize = 80;

/// What the cover shows beside the clock. Nothing of it is private unless the
/// user's setting says so.
#[derive(Debug, Clone, Default)]
pub struct Cover {
    pub weather: Option<String>,
    pub music: Option<Music>,
    /// Notices since the screen locked.
    pub notices: u32,
    /// The programs they came from.
    pub from: Vec<Picture>,
    /// What they say, only if allowed.
    pub lines: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub struct Music {
    pub title: String,
    pub artist: String,
    pub playing: bool,
    pub art: Option<image::Handle>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Media {
    Previous,
    PlayPause,
    Next,
}

/// `words`, or as much of them as fits in `width` with "…" after it.
fn fit(words: &str, size: f32, font: iced::Font, width: f32) -> String {
    let wide = |s: &str| {
        Paragraph::with_text(Text {
            content: s,
            bounds: iced::Size::INFINITE,
            size: size.into(),
            line_height: text::LineHeight::default(),
            font,
            align_x: text::Alignment::Default,
            align_y: iced::alignment::Vertical::Top,
            shaping: text::Shaping::Advanced,
            wrapping: text::Wrapping::None,
        })
        .min_bounds()
        .width
    };
    if wide(words) <= width {
        return words.to_owned();
    }
    let ends: Vec<usize> = words.char_indices().map(|c| c.0).collect();
    let cut = |n: usize| format!("{}…", words[..ends[n]].trim_end());
    // The longest beginning that still fits.
    let (mut low, mut high) = (0, ends.len() - 1);
    while low < high {
        let mid = (low + high).div_ceil(2);
        if wide(&cut(mid)) <= width {
            low = mid;
        } else {
            high = mid - 1;
        }
    }
    cut(low)
}

/// Another program's words made fit to show: one line, no marks that turn the
/// reading direction, and no more than 80 characters.
pub fn plain(words: &str) -> String {
    let fit = words.chars().filter_map(|c| match c {
        '\n' | '\r' | '\t' | '\u{2028}' | '\u{2029}' => Some(' '),
        '\u{061C}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' => None,
        c if c.is_control() => None,
        c => Some(c),
    });
    let mut out: String = fit.take(CUT + 1).collect();
    if out.chars().count() > CUT {
        out.pop();
        out.pop();
        out.push('…');
    }
    out
}

impl Screen {
    fn media_button<'a>(&self, path: &'static str, what: Media) -> Element<'a, Message> {
        let Colours { ink, accent, .. } = self.colours();
        let on = self.focused(Control::Media(what));
        button(container(glyph::line(path, 20.0, ink)).center(Length::Fill))
            .width(44)
            .height(44)
            .padding(0)
            .on_press(Message::Act(super::Act::Media(what)))
            .style(move |_, status| button::Style {
                background: (status == button::Status::Hovered)
                    .then_some(Background::Color(Color { a: 0.14, ..ink })),
                border: Border {
                    color: if on { accent } else { Color::TRANSPARENT },
                    width: 2.0,
                    radius: 22.0.into(),
                },
                ..button::Style::default()
            })
            .into()
    }

    fn music<'a>(&'a self, music: &'a Music, width: f32) -> Element<'a, Message> {
        let Colours {
            ink, soft, surface, ..
        } = self.colours();
        let art: Element<'a, Message> = match &music.art {
            Some(handle) => image(handle.clone()).width(56).height(56).into(),
            None => container(glyph::line(glyph::AUDIO, 26.0, soft))
                .center(56)
                .style(move |_| {
                    container::background(Color { a: 0.12, ..ink }).border(Border::default().rounded(8))
                })
                .into(),
        };
        // What the picture, the three buttons and the gaps leave over.
        let room = width - 232.0;
        let bold = weight(iced::font::Weight::Semibold);
        let words = column![
            text(fit(&music.title, 15.0, bold, room))
                .size(15)
                .color(ink)
                .font(bold)
                .wrapping(text::Wrapping::None),
            text(fit(&music.artist, 13.0, nexus_ui::ui_font(), room))
                .size(13)
                .color(soft)
                .wrapping(text::Wrapping::None),
        ]
        .spacing(2);
        let play = if music.playing { glyph::PAUSE } else { glyph::PLAY };
        container(
            row![
                art,
                container(words).width(Length::Fill).clip(true),
                row![
                    self.media_button(glyph::PREVIOUS, Media::Previous),
                    self.media_button(play, Media::PlayPause),
                    self.media_button(glyph::NEXT, Media::Next),
                ]
            ]
            .spacing(12)
            .align_y(Alignment::Center),
        )
        .padding(10)
        .width(width)
        .style(move |_| container::background(surface).border(Border::default().rounded(16)))
        .into()
    }

    /// The bell with the number of notices and where they came from.
    fn bell(&self) -> Element<'_, Message> {
        let Colours {
            ink, soft, surface, ..
        } = self.colours();
        let cover = &self.cover;
        let mut head = row![
            glyph::line(glyph::BELL, 20.0, ink),
            text(cover.notices.to_string()).size(17).color(ink).font(weight(iced::font::Weight::Semibold)),
        ]
        .spacing(8)
        .align_y(Alignment::Center);
        if !cover.from.is_empty() {
            head = head.push(space().width(4));
            for picture in &cover.from {
                head = head.push(picture.view(20.0, 1.0));
            }
        }
        let mut all = column![head].spacing(4).align_x(Alignment::Center);
        for line in &cover.lines {
            let line = fit(line, 13.0, nexus_ui::ui_font(), 390.0);
            all = all.push(text(line).size(13).color(soft).wrapping(text::Wrapping::None));
        }
        container(container(all).max_width(420).clip(true))
            .padding([6, 14])
            .style(move |_| container::background(surface).border(Border::default().rounded(18)))
            .into()
    }

    pub(super) fn cover_view(&self, size: iced::Size) -> Element<'_, Message> {
        let Colours { ink, soft, .. } = self.colours();
        let small = size.height < 560.0;
        let top = size.height * if small { 0.05 } else { 0.11 };
        let clock = (size.height * 0.15).clamp(56.0, 128.0);
        let mut date = Self::date();
        if let Some(weather) = &self.cover.weather {
            date = format!("{date}  ·  {weather}");
        }
        let mut all = column![
            space().height(top),
            text(self.time()).size(clock).color(ink).font(weight(iced::font::Weight::Light)),
            text(date).size(21).color(ink),
        ]
        .width(Length::Fill)
        .align_x(Alignment::Center)
        .spacing(4);
        if self.cover.notices > 0 {
            all = all.push(space().height(8)).push(self.bell());
        }
        all = all.push(space().height(Length::Fill));
        if let Some(music) = &self.cover.music {
            all = all.push(self.music(music, (size.width - 32.0).min(440.0)));
        }
        all = all
            .push(space().height(10))
            .push(text("Press a key or swipe up to sign in").size(13).color(soft))
            // Clear of the buttons in the corner on a narrow screen.
            .push(space().height(if size.width < 900.0 { 68.0 } else { 24.0 }));
        all.into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hostile_words_are_one_short_line() {
        let got = plain(&format!("a\nb\u{202E}c\u{0007}{}", "x".repeat(200)));
        assert!(got.starts_with("a bcx"));
        assert_eq!(got.chars().count(), CUT);
        assert!(got.ends_with('…'));
        assert_eq!(plain("தமிழ்"), "தமிழ்");
    }
}
